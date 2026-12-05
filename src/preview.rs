use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

use gtk::prelude::*;

use crate::ffmpeg::{format_short, format_timecode};

/// The embedded video preview: a picture, a play button, a seek bar and a
/// time label. It is deliberately unobtrusive — trimming is still driven by
/// the start/end fields.
#[derive(Clone)]
pub struct Preview {
    root: gtk::Box,
    video: gtk::Video,
    play_button: gtk::Button,
    scale: gtk::Scale,
    time_label: gtk::Label,
    stream: Rc<RefCell<Option<gtk::MediaStream>>>,
    fallback_duration: Rc<Cell<f64>>,
    last_playing: Rc<Cell<bool>>,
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

        let seek_stream = stream.clone();
        scale.connect_change_value(move |_, _, value| {
            if let Some(stream) = seek_stream.borrow().as_ref() {
                stream.seek((value.max(0.0) * 1_000_000.0) as i64);
            }
            gtk::glib::Propagation::Proceed
        });

        let play_stream = stream.clone();
        play_button.connect_clicked(move |_| {
            let stream = play_stream.borrow();
            let Some(stream) = stream.as_ref() else {
                return;
            };
            if stream.is_playing() {
                stream.pause();
            } else {
                let duration = stream.duration();
                if stream.is_ended() || (duration > 0 && stream.timestamp() >= duration - 100_000) {
                    stream.seek(0);
                }
                stream.play();
            }
        });

        Self {
            root,
            video,
            play_button,
            scale,
            time_label,
            stream,
            fallback_duration,
            last_playing,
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
        self.video.set_file(None::<&gio::File>);
        self.video.set_file(Some(&gio::File::for_path(path)));
        let stream = self.video.media_stream();
        if let Some(stream) = &stream {
            stream.set_loop(false);
        }
        *self.stream.borrow_mut() = stream;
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
        self.update_time_label(0.0, seconds);
    }

    pub fn pause(&self) {
        if let Some(stream) = self.stream.borrow().as_ref() {
            stream.pause();
        }
    }

    /// Current playhead position in seconds.
    pub fn position(&self) -> f64 {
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

        let position = (stream.timestamp().max(0) as f64 / 1_000_000.0).min(total);
        self.scale.adjustment().set_value(position);
        self.update_time_label(position, total);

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

    fn update_time_label(&self, position: f64, total: f64) {
        self.time_label.set_text(&format!(
            "{} / {}",
            format_short(position),
            format_short(total)
        ));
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
