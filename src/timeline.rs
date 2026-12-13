use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::cairo;
use gtk::prelude::*;
use gtk::{gdk, glib};

use crate::ffmpeg::{format_short, format_timecode};
use crate::i18n::I18n;

const PAD: f64 = 14.0;
const RULER_H: f64 = 26.0;
const TRACK_TOP: f64 = 34.0;
const TRACK_H: f64 = 76.0;
const AUDIO_TOP: f64 = 116.0;
const AUDIO_H: f64 = 20.0;
const HEIGHT: i32 = 146;
const HANDLE: f64 = 8.0;
const MIN_SEGMENT: f64 = 0.08;
const DEFAULT_PX: f64 = 70.0;
const MIN_PX: f64 = 8.0;
const MAX_PX: f64 = 600.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
}

impl Segment {
    pub fn duration(self) -> f64 {
        (self.end - self.start).max(0.0)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Project {
    pub segments: Vec<Segment>,
    pub source_duration: f64,
}

impl Project {
    pub fn from_source(duration: f64) -> Self {
        let duration = duration.max(0.0);
        Self {
            segments: if duration > 0.0 {
                vec![Segment {
                    start: 0.0,
                    end: duration,
                }]
            } else {
                Vec::new()
            },
            source_duration: duration,
        }
    }

    pub fn duration(&self) -> f64 {
        self.segments.iter().map(|segment| segment.duration()).sum()
    }

    pub fn start_at(&self, index: usize) -> f64 {
        self.segments
            .iter()
            .take(index)
            .map(|segment| segment.duration())
            .sum()
    }

    /// Maps an output-timeline position to a clip and a source position.
    pub fn locate(&self, output: f64) -> Option<(usize, f64)> {
        if self.segments.is_empty() {
            return None;
        }
        let total = self.duration();
        let target = output.clamp(0.0, total);
        let mut acc = 0.0;
        for (index, segment) in self.segments.iter().enumerate() {
            let duration = segment.duration();
            if target < acc + duration - 0.000_001 || index + 1 == self.segments.len() {
                let offset = (target - acc).clamp(0.0, duration);
                return Some((index, (segment.start + offset).max(0.0)));
            }
            acc += duration;
        }
        None
    }

    pub fn source_to_output(&self, index: usize, source: f64) -> f64 {
        let Some(segment) = self.segments.get(index) else {
            return 0.0;
        };
        self.start_at(index) + (source - segment.start).clamp(0.0, segment.duration())
    }

    /// Splits the clip under `output`. Returns the index of the new right part.
    pub fn split(&mut self, output: f64) -> Option<usize> {
        let (index, source) = self.locate(output)?;
        let segment = self.segments[index];
        if source - segment.start < MIN_SEGMENT || segment.end - source < MIN_SEGMENT {
            return None;
        }
        self.segments[index].end = source;
        self.segments.insert(
            index + 1,
            Segment {
                start: source,
                end: segment.end,
            },
        );
        Some(index + 1)
    }

    pub fn remove(&mut self, index: usize) -> bool {
        if self.segments.len() <= 1 || index >= self.segments.len() {
            return false;
        }
        self.segments.remove(index);
        true
    }

    pub fn move_segment(&mut self, from: usize, to: usize) -> bool {
        if from >= self.segments.len() || to >= self.segments.len() || from == to {
            return false;
        }
        let segment = self.segments.remove(from);
        self.segments.insert(to, segment);
        true
    }

    pub fn trim(&mut self, index: usize, start: f64, end: f64) -> bool {
        let Some(segment) = self.segments.get_mut(index) else {
            return false;
        };
        let start = start.clamp(0.0, self.source_duration.max(0.0));
        let end = end.clamp(0.0, self.source_duration.max(0.0));
        if end - start < MIN_SEGMENT {
            return false;
        }
        *segment = Segment { start, end };
        true
    }

    /// Nearest gap between clips for a drop at `output`. Using the clip
    /// midpoint means dragging a clip over the second half of its neighbour
    /// inserts after it rather than being a no-op.
    pub fn insertion_index(&self, output: f64) -> usize {
        let mut acc = 0.0;
        for (index, segment) in self.segments.iter().enumerate() {
            let duration = segment.duration();
            if output < acc + duration / 2.0 {
                return index;
            }
            acc += duration;
        }
        self.segments.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Start,
    End,
}

#[derive(Debug, Clone)]
enum DragMode {
    Scrub,
    Trim {
        index: usize,
        side: Side,
        original: Project,
        changed: bool,
    },
    Move {
        index: usize,
        original: Project,
        target: usize,
        active: bool,
    },
}

#[derive(Debug, Clone)]
struct Drag {
    start_x: f64,
    mode: DragMode,
}

struct Callbacks {
    seek: Box<dyn Fn(f64)>,
    changed: Box<dyn Fn()>,
    selection: Box<dyn Fn(Option<usize>)>,
    toggle_play: Box<dyn Fn()>,
}

struct Ui {
    play_button: gtk::Button,
    split_button: gtk::Button,
    delete_button: gtk::Button,
    undo_button: gtk::Button,
    redo_button: gtk::Button,
    zoom_out: gtk::Button,
    zoom_in: gtk::Button,
    zoom_fit: gtk::Button,
    time_label: gtk::Label,
}

struct State {
    project: RefCell<Project>,
    history: RefCell<Vec<Project>>,
    redo: RefCell<Vec<Project>>,
    selected: Cell<Option<usize>>,
    playhead: Cell<f64>,
    px_per_sec: Cell<f64>,
    fit_mode: Cell<bool>,
    fit_width: Cell<f64>,
    drag: RefCell<Option<Drag>>,
    playing: Cell<bool>,
    loaded: Cell<bool>,
    callbacks: RefCell<Option<Callbacks>>,
    ui: RefCell<Option<Ui>>,
    drawing: RefCell<Option<gtk::DrawingArea>>,
}

#[derive(Clone)]
pub struct Timeline {
    root: gtk::Box,
    drawing: gtk::DrawingArea,
    scroll: gtk::ScrolledWindow,
    play_button: gtk::Button,
    split_button: gtk::Button,
    delete_button: gtk::Button,
    undo_button: gtk::Button,
    redo_button: gtk::Button,
    zoom_out: gtk::Button,
    zoom_in: gtk::Button,
    zoom_fit: gtk::Button,
    state: Rc<State>,
}

impl Timeline {
    pub fn new() -> Self {
        let state = Rc::new(State {
            project: RefCell::new(Project::default()),
            history: RefCell::new(Vec::new()),
            redo: RefCell::new(Vec::new()),
            selected: Cell::new(None),
            playhead: Cell::new(0.0),
            px_per_sec: Cell::new(DEFAULT_PX),
            fit_mode: Cell::new(true),
            fit_width: Cell::new(0.0),
            drag: RefCell::new(None),
            playing: Cell::new(false),
            loaded: Cell::new(false),
            callbacks: RefCell::new(None),
            ui: RefCell::new(None),
            drawing: RefCell::new(None),
        });

        let play_button = icon_button("media-playback-start-symbolic");
        let split_button = icon_button("edit-cut-symbolic");
        let delete_button = icon_button("user-trash-symbolic");
        let undo_button = icon_button("edit-undo-symbolic");
        let redo_button = icon_button("edit-redo-symbolic");
        let zoom_out = icon_button("zoom-out-symbolic");
        let zoom_in = icon_button("zoom-in-symbolic");
        let zoom_fit = icon_button("zoom-fit-best-symbolic");

        let time_label = gtk::Label::new(Some("00:00:00.000 / 00:00:00.000"));
        time_label.add_css_class("time-label");
        time_label.add_css_class("dim-label");
        time_label.set_xalign(1.0);

        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        toolbar.add_css_class("timeline-toolbar");
        toolbar.append(&play_button);
        toolbar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        toolbar.append(&split_button);
        toolbar.append(&delete_button);
        toolbar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        toolbar.append(&undo_button);
        toolbar.append(&redo_button);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        toolbar.append(&spacer);
        toolbar.append(&time_label);
        toolbar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        toolbar.append(&zoom_out);
        toolbar.append(&zoom_in);
        toolbar.append(&zoom_fit);

        let drawing = gtk::DrawingArea::new();
        drawing.set_content_height(HEIGHT);
        drawing.set_hexpand(true);
        drawing.set_vexpand(false);
        drawing.add_css_class("timeline-surface");
        drawing.set_cursor_from_name(Some("default"));
        drawing.set_focusable(true);

        let scroll = gtk::ScrolledWindow::new();
        scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
        scroll.set_child(Some(&drawing));
        scroll.set_hexpand(true);
        scroll.set_vexpand(false);
        scroll.add_css_class("timeline-scroll");

        let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
        root.add_css_class("timeline");
        root.append(&toolbar);
        root.append(&scroll);

        let this = Self {
            root,
            drawing: drawing.clone(),
            scroll: scroll.clone(),
            play_button: play_button.clone(),
            split_button: split_button.clone(),
            delete_button: delete_button.clone(),
            undo_button: undo_button.clone(),
            redo_button: redo_button.clone(),
            zoom_out: zoom_out.clone(),
            zoom_in: zoom_in.clone(),
            zoom_fit: zoom_fit.clone(),
            state: state.clone(),
        };

        *state.ui.borrow_mut() = Some(Ui {
            play_button: play_button.clone(),
            split_button: split_button.clone(),
            delete_button: delete_button.clone(),
            undo_button: undo_button.clone(),
            redo_button: redo_button.clone(),
            zoom_out: zoom_out.clone(),
            zoom_in: zoom_in.clone(),
            zoom_fit: zoom_fit.clone(),
            time_label: time_label.clone(),
        });
        *state.drawing.borrow_mut() = Some(drawing.clone());

        let sx = state.clone();
        play_button.connect_clicked(move |_| {
            if let Some(callbacks) = sx.callbacks.borrow().as_ref() {
                (callbacks.toggle_play)();
            }
        });

        let sx = state.clone();
        let timeline = this.clone();
        split_button.connect_clicked(move |_| {
            timeline.split_at_playhead();
            let _ = &sx;
        });

        let sx = state.clone();
        delete_button.connect_clicked(move |_| {
            Self::delete_selected_state(&sx);
        });

        let sx = state.clone();
        undo_button.connect_clicked(move |_| {
            Self::undo_state(&sx);
        });
        let sx = state.clone();
        redo_button.connect_clicked(move |_| {
            Self::redo_state(&sx);
        });

        let sx = state.clone();
        let drawing_for_zoom = drawing.clone();
        zoom_out.connect_clicked(move |_| {
            sx.fit_mode.set(false);
            let px = (sx.px_per_sec.get() / 1.4).clamp(MIN_PX, MAX_PX);
            sx.px_per_sec.set(px);
            resize(&sx, &drawing_for_zoom);
            drawing_for_zoom.queue_draw();
        });
        let sx = state.clone();
        let drawing_for_zoom = drawing.clone();
        zoom_in.connect_clicked(move |_| {
            sx.fit_mode.set(false);
            let px = (sx.px_per_sec.get() * 1.4).clamp(MIN_PX, MAX_PX);
            sx.px_per_sec.set(px);
            resize(&sx, &drawing_for_zoom);
            drawing_for_zoom.queue_draw();
        });
        let sx = state.clone();
        let drawing_for_fit = drawing.clone();
        let scroll_for_fit = scroll.clone();
        zoom_fit.connect_clicked(move |_| {
            fit(&sx, &drawing_for_fit, &scroll_for_fit);
        });

        let draw_state = state.clone();
        drawing.set_draw_func(move |area, cr, width, _height| {
            draw_timeline(&draw_state, area, cr, width as f64);
        });

        let press_state = state.clone();
        let drawing_for_press = drawing.clone();
        let click = gtk::GestureClick::new();
        click.set_button(1);
        click.connect_pressed(move |_, _, x, y| {
            begin_drag(&press_state, &drawing_for_press, x, y);
        });
        let release_state = state.clone();
        let drawing_for_release = drawing.clone();
        click.connect_released(move |_, _, x, _y| {
            end_drag(&release_state, &drawing_for_release, x);
        });
        drawing.add_controller(click);

        let motion_state = state.clone();
        let drawing_for_motion = drawing.clone();
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(move |_, x, _y| {
            update_drag(&motion_state, &drawing_for_motion, x);
        });
        drawing.add_controller(motion);

        let map_state = state.clone();
        let map_drawing = drawing.clone();
        let map_scroll = scroll.clone();
        drawing.connect_map(move |_| {
            if map_state.loaded.get() {
                fit(&map_state, &map_drawing, &map_scroll);
            }
        });

        // The window manager can resize the window after it is mapped (for
        // example when the default size does not fit the screen). Re-fit when
        // that happens, but leave a manual zoom level alone.
        let watch_state = state.clone();
        let watch_drawing = drawing.clone();
        let watch_scroll = scroll.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
            if watch_state.loaded.get() && watch_state.fit_mode.get() {
                let width = watch_scroll.width() as f64;
                if width > 0.0 && (width - watch_state.fit_width.get()).abs() > 1.0 {
                    fit(&watch_state, &watch_drawing, &watch_scroll);
                }
            }
            glib::ControlFlow::Continue
        });

        this.refresh_controls();
        this.refresh_time();
        this
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    pub fn set_callbacks(
        &self,
        seek: Box<dyn Fn(f64)>,
        changed: Box<dyn Fn()>,
        selection: Box<dyn Fn(Option<usize>)>,
        toggle_play: Box<dyn Fn()>,
    ) {
        *self.state.callbacks.borrow_mut() = Some(Callbacks {
            seek,
            changed,
            selection,
            toggle_play,
        });
    }

    pub fn load(&self, project: Project) {
        self.state.history.borrow_mut().clear();
        self.state.redo.borrow_mut().clear();
        self.state.selected.set(if project.segments.is_empty() {
            None
        } else {
            Some(0)
        });
        self.state.playhead.set(0.0);
        self.state.loaded.set(!project.segments.is_empty());
        *self.state.project.borrow_mut() = project;
        self.state.px_per_sec.set(DEFAULT_PX);
        resize(&self.state, &self.drawing);
        self.refresh_controls();
        self.refresh_time();
        self.drawing.queue_draw();

        let state = self.state.clone();
        let drawing = self.drawing.clone();
        let scroll = self.scroll.clone();
        glib::idle_add_local_once(move || {
            if state.loaded.get() {
                fit(&state, &drawing, &scroll);
            }
        });

        if let Some(callbacks) = self.state.callbacks.borrow().as_ref() {
            (callbacks.selection)(self.state.selected.get());
            (callbacks.changed)();
        }
    }

    pub fn project(&self) -> Project {
        self.state.project.borrow().clone()
    }

    pub fn playhead(&self) -> f64 {
        self.state.playhead.get()
    }

    pub fn set_playhead(&self, seconds: f64) {
        let total = self.state.project.borrow().duration();
        let seconds = seconds.clamp(0.0, total);
        self.state.playhead.set(seconds);
        self.refresh_time();

        // Keep the playhead on screen while playback runs or after edits move
        // it. The timeline is wider than the viewport once it is zoomed in.
        let x = PAD + seconds * self.state.px_per_sec.get();
        let adjustment = self.scroll.hadjustment();
        let value = adjustment.value();
        let page = adjustment.page_size();
        if page > 0.0 && (x < value + 24.0 || x > value + page - 48.0) {
            let target = (x - page * 0.35).clamp(
                adjustment.lower(),
                (adjustment.upper() - page).max(adjustment.lower()),
            );
            adjustment.set_value(target);
        }
        self.drawing.queue_draw();
    }

    pub fn set_playing(&self, playing: bool) {
        self.state.playing.set(playing);
        self.play_button.set_icon_name(if playing {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        });
    }

    pub fn split_at_playhead(&self) {
        split_at(&self.state, self.state.playhead.get());
    }

    pub fn delete_selected(&self) {
        let state = &self.state;
        let Some(index) = state.selected.get() else {
            return;
        };
        if state.project.borrow().segments.len() <= 1 {
            return;
        }
        push_history(state);
        let removed = state.project.borrow_mut().remove(index);
        if !removed {
            state.history.borrow_mut().pop();
            return;
        }
        let new_len = state.project.borrow().segments.len();
        state.selected.set(if new_len == 0 {
            None
        } else {
            Some(index.min(new_len - 1))
        });
        state
            .playhead
            .set(state.playhead.get().min(state.project.borrow().duration()));
        after_edit(state);
    }

    pub fn undo(&self) {
        let state = &self.state;
        let Some(previous) = state.history.borrow_mut().pop() else {
            return;
        };
        let current = state.project.borrow().clone();
        state.redo.borrow_mut().push(current);
        *state.project.borrow_mut() = previous;
        normalize_after_project_change(state);
        after_edit(state);
    }

    pub fn redo(&self) {
        let state = &self.state;
        let Some(next) = state.redo.borrow_mut().pop() else {
            return;
        };
        let current = state.project.borrow().clone();
        state.history.borrow_mut().push(current);
        *state.project.borrow_mut() = next;
        normalize_after_project_change(state);
        after_edit(state);
    }

    pub fn retranslate(&self, i18n: &I18n) {
        self.play_button
            .set_tooltip_text(Some(&i18n.t("play_pause")));
        self.split_button
            .set_tooltip_text(Some(&i18n.t("split_at_playhead")));
        self.delete_button
            .set_tooltip_text(Some(&i18n.t("delete_segment")));
        self.undo_button.set_tooltip_text(Some(&i18n.t("undo")));
        self.redo_button.set_tooltip_text(Some(&i18n.t("redo")));
        self.zoom_out.set_tooltip_text(Some(&i18n.t("zoom_out")));
        self.zoom_in.set_tooltip_text(Some(&i18n.t("zoom_in")));
        self.zoom_fit.set_tooltip_text(Some(&i18n.t("zoom_fit")));
        self.drawing
            .set_tooltip_text(Some(&i18n.t("timeline_hint")));
    }

    fn refresh_time(&self) {
        refresh_time_state(&self.state);
    }

    fn refresh_controls(&self) {
        refresh_controls_state(&self.state);
    }

    fn delete_selected_state(state: &Rc<State>) {
        let Some(index) = state.selected.get() else {
            return;
        };
        if state.project.borrow().segments.len() <= 1 {
            return;
        }
        push_history(state);
        if !state.project.borrow_mut().remove(index) {
            state.history.borrow_mut().pop();
            return;
        }
        let new_len = state.project.borrow().segments.len();
        state
            .selected
            .set(Some(index.min(new_len.saturating_sub(1))));
        state
            .playhead
            .set(state.playhead.get().min(state.project.borrow().duration()));
        after_edit(state);
    }

    fn undo_state(state: &Rc<State>) {
        let Some(previous) = state.history.borrow_mut().pop() else {
            return;
        };
        let current = state.project.borrow().clone();
        state.redo.borrow_mut().push(current);
        *state.project.borrow_mut() = previous;
        normalize_after_project_change(state);
        after_edit(state);
    }

    fn redo_state(state: &Rc<State>) {
        let Some(next) = state.redo.borrow_mut().pop() else {
            return;
        };
        let current = state.project.borrow().clone();
        state.history.borrow_mut().push(current);
        *state.project.borrow_mut() = next;
        normalize_after_project_change(state);
        after_edit(state);
    }
}

fn icon_button(icon: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.add_css_class("flat");
    button.set_valign(gtk::Align::Center);
    button
}

fn set_selection(state: &Rc<State>, index: Option<usize>) {
    let index = index.filter(|index| *index < state.project.borrow().segments.len());
    if state.selected.get() == index {
        return;
    }
    state.selected.set(index);
    if let Some(callbacks) = state.callbacks.borrow().as_ref() {
        (callbacks.selection)(index);
    }
    refresh_controls_state(state);
    redraw(state);
}

fn redraw(state: &Rc<State>) {
    if let Some(drawing) = state.drawing.borrow().as_ref() {
        drawing.queue_draw();
    }
}

fn push_history(state: &Rc<State>) {
    state
        .history
        .borrow_mut()
        .push(state.project.borrow().clone());
    state.redo.borrow_mut().clear();
}

fn normalize_after_project_change(state: &Rc<State>) {
    let length = state.project.borrow().segments.len();
    let selected = state.selected.get().map(|index| {
        if length == 0 {
            0
        } else {
            index.min(length - 1)
        }
    });
    state
        .selected
        .set(if length == 0 { None } else { selected });
    state
        .playhead
        .set(state.playhead.get().min(state.project.borrow().duration()));
}

fn after_edit(state: &Rc<State>) {
    normalize_after_project_change(state);
    refresh_controls_state(state);
    refresh_time_state(state);
    if let Some(callbacks) = state.callbacks.borrow().as_ref() {
        (callbacks.selection)(state.selected.get());
        (callbacks.changed)();
        (callbacks.seek)(state.playhead.get());
    }
    redraw(state);
}

fn refresh_controls_state(state: &Rc<State>) {
    let ui = state.ui.borrow();
    let Some(ui) = ui.as_ref() else {
        return;
    };
    let loaded = state.loaded.get() && !state.project.borrow().segments.is_empty();
    ui.play_button.set_sensitive(loaded);
    ui.split_button.set_sensitive(loaded);
    ui.delete_button.set_sensitive(
        loaded && state.selected.get().is_some() && state.project.borrow().segments.len() > 1,
    );
    ui.undo_button
        .set_sensitive(!state.history.borrow().is_empty());
    ui.redo_button
        .set_sensitive(!state.redo.borrow().is_empty());
    ui.zoom_out.set_sensitive(loaded);
    ui.zoom_in.set_sensitive(loaded);
    ui.zoom_fit.set_sensitive(loaded);
}

fn refresh_time_state(state: &Rc<State>) {
    let ui = state.ui.borrow();
    let Some(ui) = ui.as_ref() else {
        return;
    };
    let total = state.project.borrow().duration();
    ui.time_label.set_text(&format!(
        "{} / {}",
        format_timecode(state.playhead.get()),
        format_timecode(total)
    ));
}

fn split_at(state: &Rc<State>, output: f64) {
    push_history(state);
    let Some(index) = state.project.borrow_mut().split(output) else {
        state.history.borrow_mut().pop();
        return;
    };
    state.selected.set(Some(index));
    after_edit(state);
}

fn begin_drag(state: &Rc<State>, drawing: &gtk::DrawingArea, x: f64, y: f64) {
    if !state.loaded.get() {
        return;
    }
    drawing.grab_focus();
    let px = state.px_per_sec.get();
    let project = state.project.borrow().clone();
    let time = time_at(x, px, project.duration());

    let hit = hit_test(&project, x, y, px);
    let mode = match hit {
        Hit::Clip { index, side } => {
            set_selection(state, Some(index));
            if let Some(side) = side {
                DragMode::Trim {
                    index,
                    side,
                    original: project.clone(),
                    changed: false,
                }
            } else {
                DragMode::Move {
                    index,
                    original: project.clone(),
                    target: index,
                    active: false,
                }
            }
        }
        Hit::Empty => DragMode::Scrub,
    };

    *state.drag.borrow_mut() = Some(Drag {
        start_x: x,
        mode: mode.clone(),
    });

    if matches!(mode, DragMode::Scrub) {
        seek_to(state, time);
    }
    drawing.queue_draw();
}

fn update_drag(state: &Rc<State>, drawing: &gtk::DrawingArea, x: f64) {
    let Some(drag) = state.drag.borrow().clone() else {
        return;
    };
    let px = state.px_per_sec.get();
    let dx = x - drag.start_x;
    let moved = dx.abs() > 3.0;

    match &drag.mode {
        DragMode::Scrub => {
            let total = state.project.borrow().duration();
            seek_to(state, time_at(x, px, total));
        }
        DragMode::Trim {
            index,
            side,
            original,
            changed,
        } => {
            if !moved {
                return;
            }
            let delta = dx / px;
            let segment = original.segments[*index];
            let (start, end) = match side {
                Side::Start => (
                    (segment.start + delta).clamp(0.0, segment.end - MIN_SEGMENT),
                    segment.end,
                ),
                Side::End => (
                    segment.start,
                    (segment.end + delta)
                        .clamp(segment.start + MIN_SEGMENT, original.source_duration),
                ),
            };
            if !*changed {
                push_history(state);
            }
            if state.project.borrow_mut().trim(*index, start, end) {
                if let Some(current) = state.drag.borrow_mut().as_mut() {
                    if let DragMode::Trim { changed, .. } = &mut current.mode {
                        *changed = true;
                    }
                }
                state
                    .playhead
                    .set(state.playhead.get().min(state.project.borrow().duration()));
                refresh_time_for(state, drawing);
                notify_changed_only(state);
                drawing.queue_draw();
            }
        }
        DragMode::Move {
            index,
            original,
            target: _,
            active,
        } => {
            if !moved && !active {
                return;
            }
            let total = original.duration();
            let time = time_at(x, px, total);
            let new_target = original.insertion_index(time);
            if let Some(current) = state.drag.borrow_mut().as_mut() {
                if let DragMode::Move { active, target, .. } = &mut current.mode {
                    *active = true;
                    *target = new_target;
                }
            }
            drawing.queue_draw();
            let _ = index;
        }
    }
}

fn end_drag(state: &Rc<State>, drawing: &gtk::DrawingArea, x: f64) {
    let Some(drag) = state.drag.borrow_mut().take() else {
        return;
    };
    let px = state.px_per_sec.get();
    match drag.mode {
        DragMode::Move {
            index,
            original,
            active,
            ..
        } => {
            if active {
                let total = original.duration();
                let time = time_at(x, px, total);
                let mut target = original.insertion_index(time);
                if target > index {
                    target -= 1;
                }
                target = target.min(original.segments.len().saturating_sub(1));
                if target != index {
                    push_history(state);
                    if !state.project.borrow_mut().move_segment(index, target) {
                        state.history.borrow_mut().pop();
                    } else {
                        state.selected.set(Some(target));
                        let project = state.project.borrow().clone();
                        state.playhead.set(project.start_at(target));
                        after_edit(state);
                    }
                }
            }
        }
        DragMode::Trim { .. } => {
            if let Some(callbacks) = state.callbacks.borrow().as_ref() {
                (callbacks.changed)();
            }
        }
        DragMode::Scrub => {}
    }
    refresh_time_for(state, drawing);
    drawing.queue_draw();
}

fn refresh_time_for(state: &Rc<State>, _drawing: &gtk::DrawingArea) {
    refresh_time_state(state);
}

fn notify_changed_only(state: &Rc<State>) {
    if let Some(callbacks) = state.callbacks.borrow().as_ref() {
        (callbacks.changed)();
    }
}

fn seek_to(state: &Rc<State>, seconds: f64) {
    let total = state.project.borrow().duration();
    let seconds = seconds.clamp(0.0, total);
    state.playhead.set(seconds);
    if let Some(callbacks) = state.callbacks.borrow().as_ref() {
        (callbacks.seek)(seconds);
    }
}

enum Hit {
    Clip { index: usize, side: Option<Side> },
    Empty,
}

fn hit_test(project: &Project, x: f64, y: f64, px: f64) -> Hit {
    if y < TRACK_TOP || y > TRACK_TOP + TRACK_H || project.segments.is_empty() {
        return Hit::Empty;
    }
    let mut acc = 0.0;
    for (index, segment) in project.segments.iter().enumerate() {
        let duration = segment.duration();
        let left = PAD + acc * px;
        let right = left + duration * px;
        if x >= left - 1.0 && x <= right + 1.0 {
            let side = if x - left <= HANDLE {
                Some(Side::Start)
            } else if right - x <= HANDLE {
                Some(Side::End)
            } else {
                None
            };
            return Hit::Clip { index, side };
        }
        acc += duration;
    }
    Hit::Empty
}

fn time_at(x: f64, px: f64, total: f64) -> f64 {
    ((x - PAD) / px).clamp(0.0, total.max(0.0))
}

fn resize(state: &Rc<State>, drawing: &gtk::DrawingArea) {
    let total = state.project.borrow().duration();
    let px = state.px_per_sec.get();
    let width = (PAD * 2.0 + total * px).max(320.0) as i32;
    drawing.set_size_request(width, HEIGHT);
    drawing.set_content_width(width);
    drawing.set_content_height(HEIGHT);
}

fn fit(state: &Rc<State>, drawing: &gtk::DrawingArea, scroll: &gtk::ScrolledWindow) {
    let total = state.project.borrow().duration();
    if total <= 0.0 {
        return;
    }
    // Labels are centered over their ticks, so symmetric padding is enough to
    // keep the first and last labels inside the drawing area.
    let available = scroll.width().max(320) as f64;
    let px = ((available - PAD * 2.0) / total).clamp(MIN_PX, MAX_PX);
    state.fit_mode.set(true);
    state.fit_width.set(available);
    state.px_per_sec.set(px);
    resize(state, drawing);
    drawing.queue_draw();
}

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, width: f64, height: f64, radius: f64) {
    let radius = radius.min(width / 2.0).min(height / 2.0).max(0.0);
    cr.new_sub_path();
    cr.arc(
        x + width - radius,
        y + radius,
        radius,
        -std::f64::consts::FRAC_PI_2,
        0.0,
    );
    cr.arc(
        x + width - radius,
        y + height - radius,
        radius,
        0.0,
        std::f64::consts::FRAC_PI_2,
    );
    cr.arc(
        x + radius,
        y + height - radius,
        radius,
        std::f64::consts::FRAC_PI_2,
        std::f64::consts::PI,
    );
    cr.arc(
        x + radius,
        y + radius,
        radius,
        std::f64::consts::PI,
        std::f64::consts::PI + std::f64::consts::FRAC_PI_2,
    );
    cr.close_path();
}

fn draw_timeline(state: &Rc<State>, area: &gtk::DrawingArea, cr: &cairo::Context, width: f64) {
    let project = state.project.borrow().clone();
    let total = project.duration();
    let px = state.px_per_sec.get();
    let selected = state.selected.get();
    let playhead = state.playhead.get();
    let drag = state.drag.borrow().clone();

    let fg = area.style_context().color();
    let accent = area
        .style_context()
        .lookup_color("accent_bg_color")
        .unwrap_or(gdk::RGBA::new(0.208, 0.518, 0.894, 1.0));
    let (fr, fgc, fb) = (fg.red() as f64, fg.green() as f64, fg.blue() as f64);
    let (ar, ag, ab) = (
        accent.red() as f64,
        accent.green() as f64,
        accent.blue() as f64,
    );

    cr.set_line_width(1.0);

    // Ruler.
    cr.set_source_rgba(fr, fgc, fb, 0.18);
    cr.move_to(0.0, RULER_H - 0.5);
    cr.line_to(width, RULER_H - 0.5);
    let _ = cr.stroke();

    if total <= 0.0 {
        cr.set_source_rgba(fr, fgc, fb, 0.5);
        cr.set_font_size(12.0);
        cr.move_to(PAD, TRACK_TOP + 28.0);
        let _ = cr.show_text("No video loaded");
        return;
    }

    let step = ruler_step(80.0 / px);
    let mut tick = 0.0;
    while tick <= total + step * 0.5 {
        let x = PAD + tick * px;
        cr.set_source_rgba(fr, fgc, fb, 0.35);
        cr.move_to(x, RULER_H - 7.0);
        cr.line_to(x, RULER_H - 1.0);
        let _ = cr.stroke();

        if tick <= total + 0.001 {
            cr.set_source_rgba(fr, fgc, fb, 0.72);
            cr.set_font_size(10.0);
            let label = ruler_label(tick, step);
            let text_width = cr
                .text_extents(&label)
                .map(|extents| extents.width())
                .unwrap_or(0.0);
            // Center the label over its tick, but keep the first and last
            // labels fully inside the drawing area.
            let label_x = (x - text_width / 2.0)
                .min(width - text_width - 2.0)
                .max(2.0);
            cr.move_to(label_x, RULER_H - 10.0);
            let _ = cr.show_text(&label);
        }
        tick += step;
    }

    // Video track background.
    cr.set_source_rgba(fr, fgc, fb, 0.06);
    rounded_rect(cr, PAD, TRACK_TOP, (total * px).max(1.0), TRACK_H, 7.0);
    let _ = cr.fill();

    let mut acc = 0.0;
    for (index, segment) in project.segments.iter().enumerate() {
        let duration = segment.duration();
        let x = PAD + acc * px;
        let clip_width = (duration * px).max(2.0);
        let is_selected = selected == Some(index);

        cr.set_source_rgba(ar, ag, ab, if is_selected { 0.42 } else { 0.24 });
        rounded_rect(cr, x, TRACK_TOP + 2.0, clip_width, TRACK_H - 4.0, 6.0);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(ar, ag, ab, if is_selected { 0.95 } else { 0.55 });
        cr.set_line_width(if is_selected { 2.0 } else { 1.0 });
        let _ = cr.stroke();

        // Subtle filmstrip divisions.
        cr.set_source_rgba(fr, fgc, fb, 0.10);
        cr.set_line_width(1.0);
        let mut divider = x + 34.0;
        while divider < x + clip_width - 6.0 {
            cr.move_to(divider, TRACK_TOP + 6.0);
            cr.line_to(divider, TRACK_TOP + TRACK_H - 6.0);
            let _ = cr.stroke();
            divider += 34.0;
        }

        if clip_width > 52.0 {
            cr.set_source_rgba(fr, fgc, fb, 0.92);
            cr.set_font_size(11.0);
            let label = format!("{}. {}", index + 1, format_short(duration));
            cr.move_to(x + 9.0, TRACK_TOP + 20.0);
            let _ = cr.show_text(&label);
            if clip_width > 96.0 {
                cr.set_source_rgba(fr, fgc, fb, 0.62);
                cr.set_font_size(9.0);
                let range = format!(
                    "{} – {}",
                    format_short(segment.start),
                    format_short(segment.end)
                );
                cr.move_to(x + 9.0, TRACK_TOP + 35.0);
                let _ = cr.show_text(&range);
            }
        }

        if is_selected {
            cr.set_source_rgba(ar, ag, ab, 1.0);
            rounded_rect(cr, x, TRACK_TOP + 2.0, 5.0, TRACK_H - 4.0, 2.0);
            let _ = cr.fill();
            rounded_rect(
                cr,
                x + clip_width - 5.0,
                TRACK_TOP + 2.0,
                5.0,
                TRACK_H - 4.0,
                2.0,
            );
            let _ = cr.fill();
        }

        // Audio lane.
        cr.set_source_rgba(ar, ag, ab, 0.10);
        rounded_rect(cr, x, AUDIO_TOP, clip_width, AUDIO_H, 4.0);
        let _ = cr.fill();
        cr.set_source_rgba(fr, fgc, fb, 0.25);
        cr.move_to(x + 2.0, AUDIO_TOP + AUDIO_H / 2.0);
        cr.line_to(x + clip_width - 2.0, AUDIO_TOP + AUDIO_H / 2.0);
        let _ = cr.stroke();

        acc += duration;
    }

    // Reorder insertion marker.
    if let Some(Drag {
        mode:
            DragMode::Move {
                active: true,
                target,
                ..
            },
        ..
    }) = drag
    {
        let x = PAD + project.start_at(target.min(project.segments.len())) * px;
        cr.set_source_rgba(ar, ag, ab, 1.0);
        cr.set_line_width(2.0);
        cr.move_to(x, TRACK_TOP + 1.0);
        cr.line_to(x, AUDIO_TOP + AUDIO_H + 1.0);
        let _ = cr.stroke();
    }

    // Playhead.
    let x = PAD + playhead * px;
    cr.set_source_rgba(1.0, 0.27, 0.23, 0.95);
    cr.set_line_width(1.5);
    cr.move_to(x, 0.0);
    cr.line_to(x, AUDIO_TOP + AUDIO_H + 2.0);
    let _ = cr.stroke();
    cr.move_to(x - 5.0, 1.0);
    cr.line_to(x + 5.0, 1.0);
    cr.line_to(x, 9.0);
    cr.close_path();
    let _ = cr.fill();
}

fn ruler_step(target: f64) -> f64 {
    const STEPS: [f64; 16] = [
        0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0,
        3600.0,
    ];
    STEPS
        .iter()
        .copied()
        .find(|step| *step >= target)
        .unwrap_or(3600.0)
}

fn ruler_label(seconds: f64, step: f64) -> String {
    if step < 1.0 {
        format!("{seconds:.1}s")
    } else {
        format_short(seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_locate() {
        let mut project = Project::from_source(10.0);
        let right = project.split(4.0).unwrap();
        assert_eq!(right, 1);
        assert_eq!(project.segments.len(), 2);
        assert_eq!(project.duration(), 10.0);
        assert_eq!(project.locate(4.0), Some((1, 4.0)));
        assert_eq!(project.locate(7.0), Some((1, 7.0)));
        assert_eq!(project.locate(2.0), Some((0, 2.0)));
    }

    #[test]
    fn remove_and_reorder() {
        let mut project = Project::from_source(10.0);
        project.split(3.0).unwrap();
        project.split(6.0).unwrap();
        assert_eq!(project.segments.len(), 3);
        assert!(project.remove(1));
        assert_eq!(project.duration(), 7.0);
        assert!(project.move_segment(1, 0));
        assert_eq!(project.segments[0].start, 6.0);
    }

    #[test]
    fn trim_respects_bounds() {
        let mut project = Project::from_source(10.0);
        assert!(project.trim(0, 2.0, 5.0));
        assert_eq!(project.duration(), 3.0);
        assert!(!project.trim(0, 5.0, 5.0));
        assert!(!project.remove(0));
    }

    #[test]
    fn insertion_index_maps_clip_centers() {
        let mut project = Project::from_source(10.0);
        project.split(4.0).unwrap();
        assert_eq!(project.insertion_index(1.0), 0);
        assert_eq!(project.insertion_index(5.0), 1);
        assert_eq!(project.insertion_index(9.0), 2);
    }
}
