use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;

use crate::ffmpeg::{format_short, format_timecode};

/// How long to wait after the last slider movement before asking GStreamer to
/// seek. Dragging the scale emits a continuous stream of values, and seeking
/// on every one of them keeps the pipeline permanently busy.
const SEEK_DEBOUNCE: Duration = Duration::from_millis(80);

/// How long a seek may take before the slider is released back to the actual
/// stream position even if the seek silently failed.
const SEEK_TIMEOUT_US: i64 = 3_000_000;

/// The playhead is considered settled on the requested position when it is
/// this close, which avoids waiting forever on rounding differences.
const SEEK_TOLERANCE: f64 = 0.15;

fn apply_pending_seek(
    stream: &Rc<RefCell<Option<gtk::MediaStream>>>,
    pending: &Rc<Cell<Option<f64>>>,
    deadline: &Rc<Cell<i64>>,
) -> bool {
    let Some(target) = pending.get() else {
        return true;
    };
    let stream = stream.borrow().as_ref().cloned();
    let Some(stream) = stream else {
        pending.set(None);
        return true;
    };
    // Seeking before the pipeline is prerolled is silently ignored; keep the
    // request queued and try again shortly.
    if !stream.is_prepared() || stream.is_seeking() {
        return false;
    }
    stream.seek((target.max(0.0) * 1_000_000.0).round() as i64);
    deadline.set(glib::monotonic_time() + SEEK_TIMEOUT_US);
    true
}

fn schedule_seek(
    stream: Rc<RefCell<Option<gtk::MediaStream>>>,
    pending: Rc<Cell<Option<f64>>>,
    deadline: Rc<Cell<i64>>,
    source: Rc<RefCell<Option<glib::SourceId>>>,
) {
    if let Some(id) = source.borrow_mut().take() {
        id.remove();
    }
    let next_source = source.clone();
    let slot = source.clone();
    let id = glib::timeout_add_local_once(SEEK_DEBOUNCE, move || {
        *slot.borrow_mut() = None;
        if !apply_pending_seek(&stream, &pending, &deadline) {
            schedule_seek(stream, pending, deadline, next_source);
        }
    });
    *source.borrow_mut() = Some(id);
}

fn set_time_text(label: &gtk::Label, position: f64, total: f64) {
    label.set_text(&format!(
        "{} / {}",
        format_short(position.max(0.0)),
        format_short(total.max(0.0))
    ));
}

/// Stop the automatic preroll playback, rewind to the requested spot and make
/// the stream audible again.
fn finish_preroll(
    stream: &gtk::MediaStream,
    preroll: &Rc<Cell<bool>>,
    pending: &Rc<Cell<Option<f64>>>,
    deadline: &Rc<Cell<i64>>,
) {
    if !preroll.replace(false) {
        return;
    }
    stream.pause();
    stream.set_muted(false);

    let target = pending.get().unwrap_or(0.0);
    let timestamp = stream.timestamp().max(0) as f64 / 1_000_000.0;
    if target > 0.0 || timestamp > SEEK_TOLERANCE {
        // Playback has advanced while prerolling (or the user already picked a
        // spot); show that frame instead of whatever happens to be on screen.
        pending.set(Some(target));
        stream.seek((target.max(0.0) * 1_000_000.0).round() as i64);
        deadline.set(glib::monotonic_time() + SEEK_TIMEOUT_US);
    }
}

/// GtkMediaStream drops a `play()` that arrives in the same main-loop turn as
/// `set_file()`, so retry until the pipeline reacts.
fn ensure_preroll(
    stream_slot: Rc<RefCell<Option<gtk::MediaStream>>>,
    preroll: Rc<Cell<bool>>,
    pending: Rc<Cell<Option<f64>>>,
    deadline: Rc<Cell<i64>>,
    generation: Rc<Cell<u64>>,
) {
    let my_generation = generation.get();
    let next_stream = stream_slot.clone();
    let next_preroll = preroll.clone();
    let next_pending = pending.clone();
    let next_deadline = deadline.clone();
    let next_generation = generation.clone();
    glib::timeout_add_local_once(Duration::from_millis(200), move || {
        if generation.get() != my_generation || !preroll.get() {
            return;
        }
        let current = stream_slot.borrow().as_ref().cloned();
        let Some(current) = current else {
            return;
        };
        if current.is_prepared() {
            finish_preroll(&current, &preroll, &pending, &deadline);
            return;
        }
        if !current.is_playing() {
            current.play();
        }
        ensure_preroll(
            next_stream,
            next_preroll,
            next_pending,
            next_deadline,
            next_generation,
        );
    });
}

/// The embedded video preview: a picture, a play button, a seek bar and a
/// time label. It is deliberately unobtrusive — trimming is still driven by
/// the start/end fields.
#[derive(Clone)]
pub struct Preview {
    root: gtk::Box,
    video: gtk::Video,
    controls: gtk::Box,
    play_button: gtk::Button,
    scale: gtk::Scale,
    time_label: gtk::Label,
    stream: Rc<RefCell<Option<gtk::MediaStream>>>,
    fallback_duration: Rc<Cell<f64>>,
    last_playing: Rc<Cell<bool>>,
    /// Position the user asked for while a seek is debounced or waiting for
    /// the stream to be prepared. `None` means the slider follows playback.
    pending_seek: Rc<Cell<Option<f64>>>,
    seek_source: Rc<RefCell<Option<glib::SourceId>>>,
    /// Monotonic deadline (µs) for an issued seek, 0 when none is running.
    seek_deadline: Rc<Cell<i64>>,
    /// True while the stream is being prepared in the background on load.
    prerolling: Rc<Cell<bool>>,
    /// Incremented for every loaded file so stale timers/signals are ignored.
    generation: Rc<Cell<u64>>,
}

impl Preview {
    pub fn new() -> Self {
        let video = gtk::Video::new();
        video.set_autoplay(false);
        video.set_hexpand(true);
        video.set_size_request(-1, 210);
        video.add_css_class("video-surface");

        let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
        frame.add_css_class("video-frame");
        frame.set_overflow(gtk::Overflow::Hidden);
        frame.append(&video);

        let play_button = gtk::Button::new();
        play_button.set_icon_name("media-playback-start-symbolic");
        play_button.add_css_class("flat");
        play_button.add_css_class("circular");
        play_button.set_valign(gtk::Align::Center);

        let adjustment = gtk::Adjustment::new(0.0, 0.0, 1.0, 1.0, 10.0, 0.0);
        let scale = gtk::Scale::new(gtk::Orientation::Horizontal, Some(&adjustment));
        scale.set_draw_value(false);
        scale.set_hexpand(true);
        scale.set_valign(gtk::Align::Center);
        scale.set_sensitive(false);

        let time_label = gtk::Label::new(Some("00:00 / 00:00"));
        time_label.add_css_class("dim-label");
        time_label.add_css_class("time-label");
        time_label.set_xalign(0.0);
        time_label.set_width_chars(14);

        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        controls.append(&play_button);
        controls.append(&scale);
        controls.append(&time_label);

        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.set_margin_top(8);
        root.set_margin_bottom(10);
        root.append(&frame);
        root.append(&controls);

        let stream: Rc<RefCell<Option<gtk::MediaStream>>> = Rc::new(RefCell::new(None));
        let fallback_duration = Rc::new(Cell::new(0.0));
        let last_playing = Rc::new(Cell::new(false));
        let pending_seek: Rc<Cell<Option<f64>>> = Rc::new(Cell::new(None));
        let seek_source: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
        let seek_deadline = Rc::new(Cell::new(0i64));
        let prerolling = Rc::new(Cell::new(false));
        let generation = Rc::new(Cell::new(0u64));

        let seek_stream = stream.clone();
        let seek_pending = pending_seek.clone();
        let seek_source_slot = seek_source.clone();
        let seek_deadline_for_scale = seek_deadline.clone();
        let seek_label = time_label.clone();
        scale.connect_change_value(move |scale, _, value| {
            let upper = scale.adjustment().upper();
            let value = value.clamp(0.0, upper);
            // Keep the UI on the requested position even while the pipeline
            // is still seeking (or not prepared yet).
            seek_pending.set(Some(value));
            set_time_text(&seek_label, value, upper);

            schedule_seek(
                seek_stream.clone(),
                seek_pending.clone(),
                seek_deadline_for_scale.clone(),
                seek_source_slot.clone(),
            );

            glib::Propagation::Proceed
        });

        let play_stream = stream.clone();
        let play_pending = pending_seek.clone();
        let play_deadline = seek_deadline.clone();
        let play_preroll = prerolling.clone();
        play_button.connect_clicked(move |_| {
            let stream = play_stream.borrow();
            let Some(stream) = stream.as_ref() else {
                return;
            };
            // From here on the user controls playback; stop automatic preroll.
            play_preroll.set(false);
            if stream.is_playing() {
                stream.pause();
                return;
            }
            // The stream is muted while it is being prerolled.
            stream.set_muted(false);
            let duration = stream.duration();
            if stream.is_ended() || (duration > 0 && stream.timestamp() >= duration - 100_000) {
                play_pending.set(None);
                play_deadline.set(0);
                stream.seek(0);
            }
            stream.play();
        });

        Self {
            root,
            video,
            controls,
            play_button,
            scale,
            time_label,
            stream,
            fallback_duration,
            last_playing,
            pending_seek,
            seek_source,
            seek_deadline,
            prerolling,
            generation,
        }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    /// Replace the current file. Playback is paused and rewound.
    pub fn load(&self, path: &Path) {
        if let Some(stream) = self.stream.borrow().as_ref() {
            stream.pause();
        }
        if let Some(id) = self.seek_source.borrow_mut().take() {
            id.remove();
        }
        self.pending_seek.set(None);
        self.seek_deadline.set(0);

        self.prerolling.set(false);
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);

        self.video.set_file(None::<&gio::File>);
        self.video.set_file(Some(&gio::File::for_path(path)));
        let stream = self.video.media_stream();
        let has_stream = stream.is_some();
        *self.stream.borrow_mut() = stream.clone();
        self.prerolling.set(has_stream);

        if let Some(stream) = &stream {
            stream.set_loop(false);
            // GtkMediaStream only starts prerolling once playback is requested,
            // and seeks issued before that point are silently dropped. Start a
            // muted playback cycle so the first frame, duration and seek
            // support are available without the user having to press Play.
            stream.set_muted(true);

            let pending = self.pending_seek.clone();
            let deadline = self.seek_deadline.clone();
            let preroll = self.prerolling.clone();
            let prepared_generation = self.generation.clone();
            stream.connect_prepared_notify(move |stream| {
                if prepared_generation.get() != generation {
                    return;
                }
                if preroll.get() {
                    finish_preroll(stream, &preroll, &pending, &deadline);
                } else {
                    stream.set_muted(false);
                }
            });

            let error_preroll = self.prerolling.clone();
            let error_pending = self.pending_seek.clone();
            let error_deadline = self.seek_deadline.clone();
            let error_generation = self.generation.clone();
            stream.connect_error_notify(move |stream| {
                if error_generation.get() != generation {
                    return;
                }
                if stream.error().is_some() {
                    error_preroll.set(false);
                    error_pending.set(None);
                    error_deadline.set(0);
                }
            });
        }

        if has_stream {
            let stream_slot = self.stream.clone();
            let preroll = self.prerolling.clone();
            let pending = self.pending_seek.clone();
            let deadline = self.seek_deadline.clone();
            let idle_generation = self.generation.clone();
            glib::idle_add_local_once(move || {
                if idle_generation.get() != generation || !preroll.get() {
                    return;
                }
                let current = stream_slot.borrow().as_ref().cloned();
                let Some(current) = current else {
                    return;
                };
                if current.is_prepared() {
                    finish_preroll(&current, &preroll, &pending, &deadline);
                    return;
                }
                if !current.is_playing() {
                    current.play();
                }
                ensure_preroll(stream_slot, preroll, pending, deadline, idle_generation);
            });
        }

        self.scale.adjustment().set_value(0.0);
        self.time_label.set_text("00:00 / 00:00");
        self.last_playing.set(false);
        self.play_button
            .set_icon_name("media-playback-start-symbolic");
    }

    pub fn set_duration(&self, seconds: f64) {
        let seconds = if seconds.is_finite() && seconds > 0.0 {
            seconds
        } else {
            0.0
        };
        self.fallback_duration.set(seconds);
        self.scale.adjustment().set_upper(seconds.max(1.0));
        self.scale.set_sensitive(seconds > 0.0);
        let position = self
            .pending_seek
            .get()
            .unwrap_or_else(|| self.scale.adjustment().value());
        self.update_time_label(position, seconds);
    }

    pub fn pause(&self) {
        if let Some(stream) = self.stream.borrow().as_ref() {
            stream.pause();
        }
    }

    /// Current playhead position in seconds.
    pub fn position(&self) -> f64 {
        if let Some(target) = self.pending_seek.get() {
            return target.max(0.0);
        }
        self.stream
            .borrow()
            .as_ref()
            .map(|stream| stream.timestamp() as f64 / 1_000_000.0)
            .unwrap_or(0.0)
            .max(0.0)
    }

    pub fn tick(&self) {
        let stream = self.stream.borrow();
        let Some(stream) = stream.as_ref() else {
            return;
        };

        let duration_us = stream.duration();
        let fallback_us = (self.fallback_duration.get() * 1_000_000.0) as i64;
        let total_us = if duration_us > 0 {
            duration_us
        } else {
            fallback_us
        };
        let total = total_us as f64 / 1_000_000.0;

        if total_us > 0 {
            let upper = total;
            let adjustment = self.scale.adjustment();
            if (adjustment.upper() - upper).abs() > 0.01 {
                adjustment.set_upper(upper);
            }
            self.scale.set_sensitive(true);
        }

        let timestamp = stream.timestamp().max(0) as f64 / 1_000_000.0;
        let position = if let Some(target) = self.pending_seek.get() {
            let deadline = self.seek_deadline.get();
            let timed_out = deadline != 0 && glib::monotonic_time() > deadline;
            let settled = stream.is_prepared()
                && !stream.is_seeking()
                && (timestamp - target).abs() <= SEEK_TOLERANCE;
            if settled || (timed_out && !stream.is_seeking()) {
                self.pending_seek.set(None);
                self.seek_deadline.set(0);
                timestamp
            } else {
                // Keep the slider at the requested spot instead of snapping
                // back to the old timestamp while the seek is in flight.
                target
            }
        } else {
            timestamp
        };

        if self.pending_seek.get().is_none() {
            self.scale.adjustment().set_value(position);
        }
        let label_position = if total > 0.0 {
            position.min(total)
        } else {
            position
        };
        self.update_time_label(label_position, total);

        let playing = stream.is_playing();
        if playing != self.last_playing.get() {
            self.last_playing.set(playing);
            self.play_button.set_icon_name(if playing {
                "media-playback-pause-symbolic"
            } else {
                "media-playback-start-symbolic"
            });
        }
    }

    /// Hide the compact transport bar when the timeline owns playback.
    pub fn set_controls_visible(&self, visible: bool) {
        self.controls.set_visible(visible);
    }

    pub fn play(&self) {
        self.prerolling.set(false);
        if let Some(stream) = self.stream.borrow().as_ref() {
            stream.set_muted(false);
            stream.play();
        }
    }

    pub fn seek(&self, seconds: f64) {
        let total = self.fallback_duration.get();
        let seconds = if total > 0.0 {
            seconds.clamp(0.0, total)
        } else {
            seconds.max(0.0)
        };
        self.pending_seek.set(Some(seconds));
        set_time_text(&self.time_label, seconds, total);
        schedule_seek(
            self.stream.clone(),
            self.pending_seek.clone(),
            self.seek_deadline.clone(),
            self.seek_source.clone(),
        );
    }

    /// Seek immediately when the stream is ready. Used when moving between
    /// clips during playback, where waiting for the slider debounce would let
    /// the old position play for another frame or two.
    pub fn seek_now(&self, seconds: f64) {
        let total = self.fallback_duration.get();
        let seconds = if total > 0.0 {
            seconds.clamp(0.0, total)
        } else {
            seconds.max(0.0)
        };
        self.pending_seek.set(Some(seconds));
        set_time_text(&self.time_label, seconds, total);
        if !apply_pending_seek(&self.stream, &self.pending_seek, &self.seek_deadline) {
            schedule_seek(
                self.stream.clone(),
                self.pending_seek.clone(),
                self.seek_deadline.clone(),
                self.seek_source.clone(),
            );
        }
    }

    pub fn is_ended(&self) -> bool {
        self.stream
            .borrow()
            .as_ref()
            .is_some_and(|stream| stream.is_ended())
    }

    fn update_time_label(&self, position: f64, total: f64) {
        set_time_text(&self.time_label, position, total);
    }

    pub fn retranslate(&self, play_tooltip: &str) {
        self.play_button.set_tooltip_text(Some(play_tooltip));
    }

    /// Used by tests and diagnostics; the full precision form of the playhead.
    #[allow(dead_code)]
    pub fn timecode(&self) -> String {
        format_timecode(self.position())
    }
}
