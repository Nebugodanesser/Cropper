use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use adw::prelude::*;

use crate::ffmpeg::{
    self, JobEvent, MediaInfo, OutputFormat, Quality, Resolution, TranscodeJob, TrimSegment,
    format_short,
};
use crate::i18n::I18n;
use crate::paths;
use crate::preview::Preview;
use crate::settings::{Appearance, Language, Settings};
use crate::timeline::{Project, Timeline};

pub const APP_ID: &str = "io.github.cropper.Cropper";

thread_local! {
    static MAIN_WINDOW: RefCell<Option<Rc<MainWindow>>> = const { RefCell::new(None) };
}

struct LoadedMedia {
    path: PathBuf,
    info: MediaInfo,
}

pub struct MainWindow {
    window: adw::ApplicationWindow,
    toast_overlay: adw::ToastOverlay,
    header_title: adw::WindowTitle,
    menu_button: gtk::MenuButton,

    file_group: adw::PreferencesGroup,
    empty_box: gtk::Box,
    empty_label: gtk::Label,
    choose_button: gtk::Button,
    preview: Preview,
    file_row: adw::ActionRow,
    file_open_button: gtk::Button,

    timeline: Timeline,
    playing: Cell<bool>,
    play_segment: Cell<Option<usize>>,

    output_group: adw::PreferencesGroup,
    format_row: adw::ComboRow,
    quality_row: adw::ComboRow,
    resolution_row: adw::ComboRow,
    folder_row: adw::ActionRow,
    folder_button: gtk::Button,

    progress_box: gtk::Box,
    progress_percent: gtk::Label,
    progress_bar: gtk::ProgressBar,
    convert_button: gtk::Button,
    cancel_button: gtk::Button,

    settings_window: adw::Window,
    settings_group: adw::PreferencesGroup,
    appearance_row: adw::ComboRow,
    language_row: adw::ComboRow,

    settings: RefCell<Settings>,
    i18n: RefCell<I18n>,
    media: RefCell<Option<LoadedMedia>>,
    job: RefCell<Option<ffmpeg::JobHandle>>,
    job_events: RefCell<Option<Receiver<JobEvent>>>,
    busy: Cell<bool>,
    updating: Cell<bool>,
    close_pending: Cell<bool>,
    codecs: ffmpeg::Codecs,
    self_weak: RefCell<Weak<MainWindow>>,
}

impl MainWindow {
    fn new(app: &adw::Application) -> Rc<Self> {
        let mut settings = Settings::load();
        let codecs = ffmpeg::Codecs::detect();
        if !codecs.hevc {
            settings.format = settings.format.without_hevc();
        }
        let formats = OutputFormat::available(codecs);
        if !formats.contains(&settings.format) {
            // The saved preset cannot be produced by this FFmpeg build (for
            // example, MP4 without libx264/libopenh264). Fall back to the first
            // preset that is actually available.
            if let Some(format) = formats.first() {
                settings.format = *format;
            }
        }
        let i18n = I18n::load(settings.language);

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title(i18n.t("window_title"))
            .default_width(1180)
            .default_height(860)
            .icon_name(APP_ID)
            .build();

        let header = adw::HeaderBar::new();
        let header_title = adw::WindowTitle::new(&i18n.t("app_name"), &i18n.t("app_subtitle"));
        header.set_title_widget(Some(&header_title));

        let menu_button = gtk::MenuButton::new();
        menu_button.set_icon_name("open-menu-symbolic");

        // Export lives in the header: it is always reachable and keeps the
        // inspector short enough to fit without scrolling on small screens.
        let convert_button = gtk::Button::with_label(&i18n.t("export_video"));
        convert_button.add_css_class("suggested-action");
        convert_button.add_css_class("pill");
        convert_button.set_valign(gtk::Align::Center);
        convert_button.set_sensitive(false);

        let progress_bar = gtk::ProgressBar::new();
        progress_bar.set_show_text(false);
        progress_bar.set_size_request(140, -1);
        progress_bar.set_valign(gtk::Align::Center);
        progress_bar.add_css_class("conversion-progress");

        let progress_percent = gtk::Label::new(Some("0%"));
        progress_percent.add_css_class("progress-percent");

        let cancel_button = gtk::Button::new();
        cancel_button.set_icon_name("media-playback-stop-symbolic");
        cancel_button.add_css_class("flat");
        cancel_button.set_tooltip_text(Some(&i18n.t("cancel")));
        cancel_button.set_valign(gtk::Align::Center);

        let progress_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        progress_box.set_valign(gtk::Align::Center);
        progress_box.set_visible(false);
        progress_box.append(&progress_bar);
        progress_box.append(&progress_percent);
        progress_box.append(&cancel_button);

        let header_end = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        header_end.set_valign(gtk::Align::Center);
        header_end.append(&convert_button);
        header_end.append(&progress_box);
        header_end.append(&menu_button);
        header.pack_end(&header_end);

        let toolbar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        toolbar.append(&header);
        let toast_overlay = adw::ToastOverlay::new();

        // The editor is split into a preview area, a right-hand inspector and
        // a full-width timeline. The timeline is pinned to the bottom so it
        // stays visible while the upper columns scroll on short windows.
        let layout = gtk::Box::new(gtk::Orientation::Vertical, 12);
        layout.set_margin_top(18);
        layout.set_margin_bottom(12);
        layout.set_margin_start(18);
        layout.set_margin_end(18);
        layout.set_vexpand(true);

        let main_box = gtk::Box::new(gtk::Orientation::Vertical, 14);
        main_box.set_vexpand(true);
        // Leave a few pixels between the cards and the scrolled window edge;
        // otherwise the viewport clips their soft shadows on both sides.
        main_box.set_margin_start(4);
        main_box.set_margin_end(4);

        let columns = gtk::Box::new(gtk::Orientation::Horizontal, 18);
        columns.set_vexpand(true);
        columns.set_homogeneous(true);
        let left_column = gtk::Box::new(gtk::Orientation::Vertical, 12);
        left_column.set_hexpand(true);
        left_column.set_valign(gtk::Align::Start);
        let right_column = gtk::Box::new(gtk::Orientation::Vertical, 14);
        right_column.set_hexpand(true);
        right_column.set_valign(gtk::Align::Start);
        columns.append(&left_column);
        columns.append(&right_column);
        main_box.append(&columns);

        let scrolled = gtk::ScrolledWindow::new();
        scrolled.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scrolled.set_vexpand(true);
        scrolled.set_child(Some(&main_box));
        layout.append(&scrolled);
        toast_overlay.set_child(Some(&layout));
        toast_overlay.set_vexpand(true);
        toolbar.append(&toast_overlay);
        window.set_content(Some(&toolbar));

        // ----- video file and preview -------------------------------------
        let file_group = adw::PreferencesGroup::new();
        let empty_box = gtk::Box::new(gtk::Orientation::Vertical, 12);
        empty_box.set_halign(gtk::Align::Center);
        empty_box.set_margin_top(30);
        empty_box.set_margin_bottom(30);
        let empty_icon = gtk::Image::from_icon_name("video-x-generic-symbolic");
        empty_icon.set_pixel_size(64);
        empty_icon.add_css_class("dim-label");
        let empty_label = gtk::Label::new(Some(&i18n.t("drop_hint")));
        empty_label.add_css_class("title-3");
        empty_label.set_wrap(true);
        empty_label.set_justify(gtk::Justification::Center);
        empty_label.set_max_width_chars(38);
        let choose_button = gtk::Button::with_label(&i18n.t("choose_video"));
        choose_button.add_css_class("pill");
        choose_button.add_css_class("suggested-action");
        choose_button.set_halign(gtk::Align::Center);
        empty_box.append(&empty_icon);
        empty_box.append(&empty_label);
        empty_box.append(&choose_button);
        file_group.add(&empty_box);

        let preview = Preview::new();
        preview.set_controls_visible(false);
        preview.widget().set_visible(false);
        file_group.add(preview.widget());

        let file_row = adw::ActionRow::new();
        file_row.set_visible(false);
        let file_open_button = gtk::Button::new();
        file_open_button.set_icon_name("document-open-symbolic");
        file_open_button.add_css_class("flat");
        file_open_button.set_valign(gtk::Align::Center);
        file_row.add_suffix(&file_open_button);
        file_group.add(&file_row);
        // AdwPreferencesGroup wraps row children in a zero-height GtkListBox
        // while the row is hidden. That empty boxed list still paints its card
        // shadow, which shows up as a grey strip under the group title.
        if let Some(list) = file_row.parent() {
            list.set_visible(false);
        }
        left_column.append(&file_group);

        // ----- output ------------------------------------------------------
        let output_group = adw::PreferencesGroup::new();
        let format_row = adw::ComboRow::new();
        format_row.add_prefix(&gtk::Image::from_icon_name("video-x-generic-symbolic"));
        let quality_row = adw::ComboRow::new();
        quality_row.add_prefix(&gtk::Image::from_icon_name(
            "applications-multimedia-symbolic",
        ));
        let resolution_row = adw::ComboRow::new();
        resolution_row.add_prefix(&gtk::Image::from_icon_name("video-display-symbolic"));
        let folder_row = adw::ActionRow::new();
        folder_row.set_activatable(false);
        let folder_button = gtk::Button::new();
        folder_button.set_icon_name("folder-open-symbolic");
        folder_button.add_css_class("flat");
        folder_button.set_valign(gtk::Align::Center);
        folder_row.add_suffix(&folder_button);
        output_group.add(&format_row);
        output_group.add(&quality_row);
        output_group.add(&resolution_row);
        output_group.add(&folder_row);
        right_column.append(&output_group);

        // The timeline spans the full width below the preview and inspector.
        let timeline = Timeline::new();
        timeline.widget().set_visible(false);
        layout.append(timeline.widget());

        // ----- settings window --------------------------------------------
        let settings_window = adw::Window::builder()
            .application(app)
            .transient_for(&window)
            .title(i18n.t("settings"))
            .default_width(460)
            .default_height(340)
            .build();
        let settings_header = adw::HeaderBar::new();
        let settings_toolbar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        settings_toolbar.append(&settings_header);
        let settings_page = adw::PreferencesPage::new();
        let settings_group = adw::PreferencesGroup::new();

        let appearance_row = adw::ComboRow::new();
        appearance_row.add_prefix(&gtk::Image::from_icon_name(
            "applications-graphics-symbolic",
        ));
        let language_row = adw::ComboRow::new();
        language_row.add_prefix(&gtk::Image::from_icon_name(
            "preferences-desktop-locale-symbolic",
        ));
        settings_group.add(&appearance_row);
        settings_group.add(&language_row);
        settings_page.add(&settings_group);
        settings_toolbar.append(&settings_page);
        settings_window.set_content(Some(&settings_toolbar));

        let this = Rc::new(Self {
            window,
            toast_overlay,
            header_title,
            menu_button,
            file_group,
            empty_box,
            empty_label,
            choose_button,
            preview,
            file_row,
            file_open_button,
            timeline,
            playing: Cell::new(false),
            play_segment: Cell::new(None),
            output_group,
            format_row,
            quality_row,
            resolution_row,
            folder_row,
            folder_button,
            progress_box,
            progress_percent,
            progress_bar,
            convert_button,
            cancel_button,
            settings_window,
            settings_group,
            appearance_row,
            language_row,
            settings: RefCell::new(settings),
            i18n: RefCell::new(i18n),
            media: RefCell::new(None),
            job: RefCell::new(None),
            job_events: RefCell::new(None),
            busy: Cell::new(false),
            updating: Cell::new(false),
            close_pending: Cell::new(false),
            codecs,
            self_weak: RefCell::new(Weak::new()),
        });
        *this.self_weak.borrow_mut() = Rc::downgrade(&this);

        let weak = this.weak();
        let seek_weak = weak.clone();
        let changed_weak = weak.clone();
        let play_weak = weak;
        this.timeline.set_callbacks(
            Box::new(move |seconds| {
                if let Some(this) = seek_weak.upgrade() {
                    this.seek_output(seconds);
                }
            }),
            Box::new(move || {
                if let Some(this) = changed_weak.upgrade() {
                    this.sync_editor();
                }
            }),
            Box::new(|_| {}),
            Box::new(move || {
                if let Some(this) = play_weak.upgrade() {
                    this.toggle_playback();
                }
            }),
        );

        let show_file_action =
            gio::SimpleAction::new("show-file", Some(gtk::glib::VariantTy::STRING));
        show_file_action.connect_activate(move |_, parameter| {
            if let Some(path) = parameter.and_then(|value| value.str()) {
                if !path.is_empty() {
                    reveal_in_file_manager(Path::new(path));
                }
            }
        });
        this.window.add_action(&show_file_action);

        let open_action = gio::SimpleAction::new("open", None);
        let weak = this.weak();
        open_action.connect_activate(move |_, _| {
            if let Some(this) = weak.upgrade() {
                this.choose_video();
            }
        });
        this.window.add_action(&open_action);
        app.set_accels_for_action("win.open", &["<Control>o"]);

        let settings_action = gio::SimpleAction::new("settings", None);
        let weak = this.weak();
        settings_action.connect_activate(move |_, _| {
            if let Some(this) = weak.upgrade() {
                this.settings_window.present();
            }
        });
        this.window.add_action(&settings_action);
        app.set_accels_for_action("win.settings", &["<Control>comma"]);

        let about_action = gio::SimpleAction::new("about", None);
        let weak = this.weak();
        about_action.connect_activate(move |_, _| {
            if let Some(this) = weak.upgrade() {
                this.show_about();
            }
        });
        this.window.add_action(&about_action);

        let convert_action = gio::SimpleAction::new("convert", None);
        let weak = this.weak();
        convert_action.connect_activate(move |_, _| {
            if let Some(this) = weak.upgrade() {
                this.start_convert();
            }
        });
        this.window.add_action(&convert_action);
        app.set_accels_for_action("win.convert", &["<Control>Return"]);

        let quit_action = gio::SimpleAction::new("quit", None);
        let weak = this.weak();
        quit_action.connect_activate(move |_, _| {
            if let Some(this) = weak.upgrade() {
                this.window.close();
            }
        });
        this.window.add_action(&quit_action);
        app.set_accels_for_action("win.quit", &["<Control>q"]);

        this.wire_actions();
        this.wire_settings();
        this.wire_drop();
        this.wire_keys();
        this.wire_window();
        this.apply_appearance();
        this.retranslate();
        this.start_tick();

        let weak = this.weak();
        gtk::glib::idle_add_local_once(move || {
            if let Some(this) = weak.upgrade() {
                if !ffmpeg::ffmpeg_available() {
                    let text = this.i18n.borrow().t("ffmpeg_missing");
                    this.toast(&text, 12);
                }
            }
        });

        this
    }

    fn weak(&self) -> Weak<MainWindow> {
        self.self_weak.borrow().clone()
    }

    fn present(&self) {
        self.window.present();
    }

    // ------------------------------------------------------------------
    // Wiring
    // ------------------------------------------------------------------

    fn wire_actions(&self) {
        let weak = self.weak();

        let this = weak.clone();
        self.choose_button.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.choose_video();
            }
        });

        let this = weak.clone();
        self.file_open_button.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.choose_video();
            }
        });

        let this = weak.clone();
        self.convert_button.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.start_convert();
            }
        });

        let this = weak.clone();
        self.cancel_button.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.cancel_job();
            }
        });

        let this = weak.clone();
        self.folder_button.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.choose_output_folder();
            }
        });

        let this = weak.clone();
        self.format_row.connect_selected_notify(move |row| {
            if let Some(this) = this.upgrade() {
                if this.updating.get() {
                    return;
                }
                let format = OutputFormat::available(this.codecs)
                    .get(row.selected() as usize)
                    .copied()
                    .unwrap_or_default();
                this.settings.borrow_mut().format = format;
                this.save_settings();
                this.update_format_hint();
                this.update_output_sensitivity();
            }
        });

        let this = weak.clone();
        self.quality_row.connect_selected_notify(move |row| {
            if let Some(this) = this.upgrade() {
                if this.updating.get() {
                    return;
                }
                this.settings.borrow_mut().quality = Quality::from_index(row.selected());
                this.save_settings();
            }
        });

        let this = weak.clone();
        self.resolution_row.connect_selected_notify(move |row| {
            if let Some(this) = this.upgrade() {
                if this.updating.get() {
                    return;
                }
                this.settings.borrow_mut().resolution = Resolution::from_index(row.selected());
                this.save_settings();
            }
        });
    }

    fn wire_settings(&self) {
        let weak = self.weak();

        let this = weak.clone();
        self.appearance_row.connect_selected_notify(move |row| {
            if let Some(this) = this.upgrade() {
                if this.updating.get() {
                    return;
                }
                this.settings.borrow_mut().appearance = match row.selected() {
                    1 => Appearance::Light,
                    2 => Appearance::Dark,
                    _ => Appearance::System,
                };
                this.apply_appearance();
                this.save_settings();
            }
        });

        let this = weak.clone();
        self.language_row.connect_selected_notify(move |row| {
            let Some(this) = this.upgrade() else {
                return;
            };
            if this.updating.get() {
                return;
            }
            let language = I18n::language_from_index(row.selected());
            // Retranslating rebuilds this combo row's model. Doing that while the
            // row is still emitting `selected` re-enters its internal list view
            // and deadlocks, so wait until the signal has been handled.
            gtk::glib::idle_add_local_once(move || this.change_language(language));
        });
    }

    fn wire_drop(&self) {
        let drop = gtk::DropTarget::new(
            gtk::gdk::FileList::static_type(),
            gtk::gdk::DragAction::COPY,
        );
        let weak = self.weak();
        drop.connect_drop(move |_, value, _, _| {
            let Ok(files) = value.get::<gtk::gdk::FileList>() else {
                return false;
            };
            let files = files.files();
            let Some(file) = files.first() else {
                return false;
            };
            let Some(path) = file.path() else {
                return false;
            };
            let Some(this) = weak.upgrade() else {
                return false;
            };
            this.load_file(path);
            true
        });
        self.window.add_controller(drop);
    }

    fn wire_keys(&self) {
        let weak = self.weak();
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, key, _, modifier| {
            use gtk::gdk::{Key, ModifierType};
            use gtk::glib::Propagation;

            let Some(this) = weak.upgrade() else {
                return Propagation::Proceed;
            };
            let focus = gtk::prelude::GtkWindowExt::focus(&this.window);
            let editing = focus.as_ref().is_some_and(|widget| {
                widget.is::<gtk::Entry>()
                    || widget.is::<gtk::TextView>()
                    || widget.is::<gtk::SpinButton>()
            });
            if editing {
                return Propagation::Proceed;
            }
            let ctrl = modifier.contains(ModifierType::CONTROL_MASK);
            let shift = modifier.contains(ModifierType::SHIFT_MASK);
            match key {
                Key::Delete | Key::KP_Delete => {
                    this.timeline.delete_selected();
                    Propagation::Stop
                }
                Key::s | Key::S if !ctrl => {
                    this.timeline.split_at_playhead();
                    Propagation::Stop
                }
                Key::space
                    if !focus
                        .as_ref()
                        .is_some_and(|widget| widget.is::<gtk::Button>()) =>
                {
                    this.toggle_playback();
                    Propagation::Stop
                }
                Key::z | Key::Z if ctrl && !shift => {
                    this.timeline.undo();
                    Propagation::Stop
                }
                Key::z | Key::Z if ctrl && shift => {
                    this.timeline.redo();
                    Propagation::Stop
                }
                Key::y | Key::Y if ctrl => {
                    this.timeline.redo();
                    Propagation::Stop
                }
                _ => Propagation::Proceed,
            }
        });
        self.window.add_controller(keys);
    }

    fn wire_window(&self) {
        let weak = self.weak();
        self.window.connect_close_request(move |window| {
            let Some(this) = weak.upgrade() else {
                return gtk::glib::Propagation::Proceed;
            };
            if this.busy.get() {
                this.close_pending.set(true);
                this.cancel_job();
                return gtk::glib::Propagation::Stop;
            }
            // This is a single-window app: closing the window must end the
            // process instead of merely hiding it and leaving a stale
            // MAIN_WINDOW entry behind for the next launch.
            this.preview.pause();
            forget_main_window(&this);
            if let Some(app) = window.application() {
                // Quit after GTK has finished closing the window; quitting
                // from inside close-request tears down surfaces mid-destroy.
                glib::idle_add_local_once(move || app.quit());
            }
            gtk::glib::Propagation::Proceed
        });
    }

    fn start_tick(&self) {
        let weak = self.weak();
        gtk::glib::timeout_add_local(Duration::from_millis(60), move || {
            let Some(this) = weak.upgrade() else {
                return gtk::glib::ControlFlow::Break;
            };
            this.preview.tick();
            this.advance_playback();
            this.drain_job_events();
            gtk::glib::ControlFlow::Continue
        });
    }

    // ------------------------------------------------------------------
    // Appearance, language and settings
    // ------------------------------------------------------------------

    fn apply_appearance(&self) {
        let scheme = match self.settings.borrow().appearance {
            Appearance::System => adw::ColorScheme::Default,
            Appearance::Light => adw::ColorScheme::ForceLight,
            Appearance::Dark => adw::ColorScheme::ForceDark,
        };
        adw::StyleManager::default().set_color_scheme(scheme);
    }

    fn save_settings(&self) {
        if let Err(error) = self.settings.borrow().save() {
            let text = self
                .i18n
                .borrow()
                .tf("settings_error", &[("error", error.to_string())]);
            self.toast(&text, 6);
        }
    }

    fn rebuild_menu(&self) {
        let i18n = self.i18n.borrow();
        let main = gio::Menu::new();
        main.append(Some(&i18n.t("settings")), Some("win.settings"));
        main.append(Some(&i18n.t("about")), Some("win.about"));
        let quit = gio::Menu::new();
        quit.append(Some(&i18n.t("quit")), Some("win.quit"));
        let menu = gio::Menu::new();
        menu.append_section(None, &main);
        menu.append_section(None, &quit);
        self.menu_button.set_menu_model(Some(&menu));
    }

    fn change_language(&self, language: Language) {
        self.settings.borrow_mut().language = language;
        self.save_settings();
        *self.i18n.borrow_mut() = I18n::load(language);
        self.retranslate();
    }

    fn retranslate(&self) {
        self.updating.set(true);
        let i18n = self.i18n.borrow();

        self.window.set_title(Some(&i18n.t("window_title")));
        self.header_title.set_title(&i18n.t("app_name"));
        self.header_title.set_subtitle(&i18n.t("app_subtitle"));
        self.menu_button.set_tooltip_text(Some(&i18n.t("menu")));
        self.rebuild_menu();

        self.file_group
            .set_title(&gtk::glib::markup_escape_text(&i18n.t("group_video")));
        self.empty_label.set_text(&i18n.t("drop_hint"));
        self.choose_button.set_label(&i18n.t("choose_video"));
        self.preview.retranslate(&i18n.t("play_pause"));
        self.file_open_button
            .set_tooltip_text(Some(&i18n.t("change_video")));

        self.timeline.retranslate(&i18n);

        self.output_group
            .set_title(&gtk::glib::markup_escape_text(&i18n.t("group_output")));
        self.format_row.set_title(&i18n.t("format"));
        self.quality_row.set_title(&i18n.t("quality"));
        self.resolution_row.set_title(&i18n.t("resolution"));
        self.folder_row.set_title(&i18n.t("save_to"));
        self.folder_button
            .set_tooltip_text(Some(&i18n.t("change_folder")));

        self.settings_window.set_title(Some(&i18n.t("settings")));
        self.settings_group
            .set_title(&gtk::glib::markup_escape_text(&i18n.t("group_interface")));
        self.appearance_row.set_title(&i18n.t("appearance"));
        self.language_row.set_title(&i18n.t("language"));

        self.update_format_hint();
        self.update_folder_subtitle();
        self.update_convert_sensitivity();

        if !self.busy.get() {
            self.convert_button.set_label(&i18n.t("export_video"));
        }
        self.cancel_button.set_tooltip_text(Some(&i18n.t("cancel")));

        let formats = OutputFormat::available(self.codecs);
        let format_labels: Vec<String> = formats
            .iter()
            .map(|format| i18n.t(format.label_key()))
            .collect();
        let quality_labels = [
            i18n.t("quality_high"),
            i18n.t("quality_standard"),
            i18n.t("quality_small"),
        ];
        let resolution_labels = [
            i18n.t("resolution_original"),
            i18n.t("resolution_2160"),
            i18n.t("resolution_1440"),
            i18n.t("resolution_1080"),
            i18n.t("resolution_720"),
            i18n.t("resolution_480"),
        ];
        let appearance_labels = [
            i18n.t("appearance_system"),
            i18n.t("appearance_light"),
            i18n.t("appearance_dark"),
        ];
        let language_labels = [
            i18n.t("language_system"),
            i18n.t("language_english"),
            i18n.t("language_russian"),
            i18n.t("language_chinese"),
            i18n.t("language_spanish"),
            i18n.t("language_french"),
            i18n.t("language_german"),
        ];

        let selected_format = formats
            .iter()
            .position(|format| *format == self.settings.borrow().format)
            .unwrap_or(0) as u32;
        apply_combo(
            &self.format_row,
            &format_labels.iter().map(String::as_str).collect::<Vec<_>>(),
            selected_format,
        );
        apply_combo(
            &self.quality_row,
            &quality_labels
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            self.settings.borrow().quality.index(),
        );
        apply_combo(
            &self.resolution_row,
            &resolution_labels
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            self.settings.borrow().resolution.index(),
        );
        apply_combo(
            &self.appearance_row,
            &appearance_labels
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            match self.settings.borrow().appearance {
                Appearance::System => 0,
                Appearance::Light => 1,
                Appearance::Dark => 2,
            },
        );
        apply_combo(
            &self.language_row,
            &language_labels
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            I18n::language_index(self.settings.borrow().language),
        );

        self.update_file_meta();
        self.update_output_sensitivity();
        drop(i18n);
        self.updating.set(false);
    }

    fn update_format_hint(&self) {
        let format = self.settings.borrow().format;
        self.format_row
            .set_subtitle(&self.i18n.borrow().t(format.hint_key()));
    }

    fn update_output_sensitivity(&self) {
        let format = self.settings.borrow().format;
        self.quality_row.set_sensitive(format.uses_quality());
        self.resolution_row.set_sensitive(format.uses_resolution());
    }

    // ------------------------------------------------------------------
    // File loading
    // ------------------------------------------------------------------

    fn choose_video(&self) {
        let i18n = self.i18n.borrow();
        let title = i18n.t("choose_video_title");
        let cancel = i18n.t("cancel");
        let open = i18n.t("choose_video");
        let dialog = gtk::FileChooserDialog::new(
            Some(&title),
            Some(&self.window),
            gtk::FileChooserAction::Open,
            &[
                (&cancel, gtk::ResponseType::Cancel),
                (&open, gtk::ResponseType::Accept),
            ],
        );
        dialog.set_modal(true);

        let filter = gtk::FileFilter::new();
        filter.set_name(Some(&i18n.t("video_files")));
        filter.add_mime_type("video/*");
        filter.add_mime_type("audio/*");
        dialog.add_filter(&filter);
        let all = gtk::FileFilter::new();
        all.set_name(Some(&i18n.t("all_files")));
        all.add_pattern("*");
        dialog.add_filter(&all);

        if let Some(media) = self.media.borrow().as_ref() {
            if let Some(parent) = media.path.parent() {
                let _ = dialog.set_current_folder(Some(&gio::File::for_path(parent)));
            }
        }
        drop(i18n);

        let weak = self.weak();
        dialog.connect_response(move |dialog, response| {
            let path = if response == gtk::ResponseType::Accept {
                dialog.file().and_then(|file| file.path())
            } else {
                None
            };
            dialog.close();
            if let (Some(path), Some(this)) = (path, weak.upgrade()) {
                this.load_file(path);
            }
        });
        dialog.present();
    }

    fn load_file(&self, path: PathBuf) {
        if self.busy.get() {
            return;
        }
        self.stop_playback();
        let path = path.canonicalize().unwrap_or(path);
        let info = match ffmpeg::probe(&path) {
            Ok(info) => info,
            Err(error) => {
                let text = self.i18n.borrow().tf("probe_failed", &[("error", error)]);
                self.toast(&text, 8);
                return;
            }
        };

        let duration = info.duration.max(0.0);
        *self.media.borrow_mut() = Some(LoadedMedia {
            path: path.clone(),
            info,
        });
        self.empty_box.set_visible(false);
        self.preview.widget().set_visible(true);
        if let Some(list) = self.file_row.parent() {
            list.set_visible(true);
        }
        self.file_row.set_visible(true);
        self.timeline.widget().set_visible(true);
        self.preview.load(&path);
        self.preview.set_duration(duration);
        self.timeline.load(Project::from_source(duration));
        self.update_file_meta();
        self.update_folder_subtitle();
        self.update_convert_sensitivity();
    }

    fn update_file_meta(&self) {
        let media = self.media.borrow();
        let Some(media) = media.as_ref() else {
            self.file_row.set_title("");
            self.file_row.set_subtitle("");
            return;
        };
        let name = media
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "video".to_string());
        self.file_row
            .set_title(&gtk::glib::markup_escape_text(&name));
        self.file_row.set_subtitle(&self.meta_text(&media.info));
    }

    fn meta_text(&self, info: &MediaInfo) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(video) = &info.video {
            parts.push(ffmpeg::codec_label(&video.codec));
            if video.width > 0 && video.height > 0 {
                parts.push(format!("{}×{}", video.width, video.height));
            }
            if let Some(fps) = video.fps {
                if fps >= 1.0 {
                    parts.push(format!("{fps:.0} fps"));
                }
            }
        } else if let Some(audio) = &info.audio {
            parts.push(ffmpeg::codec_label(&audio.codec));
            if audio.channels > 0 {
                parts.push(format!("{} ch", audio.channels));
            }
        }
        if info.duration > 0.0 {
            parts.push(format_short(info.duration));
        }
        if info.size > 0 {
            parts.push(format_size(info.size));
        }
        parts.join(" · ")
    }

    // ------------------------------------------------------------------
    // Timeline
    // ------------------------------------------------------------------

    fn sync_editor(&self) {
        if self.playing.get() {
            self.stop_playback();
        }
        self.update_convert_sensitivity();
        if let Some(media) = self.media.borrow().as_ref() {
            self.preview.set_duration(media.info.duration);
        }
    }

    fn seek_output(&self, output: f64) {
        if self.playing.get() {
            self.stop_playback();
        }
        let project = self.timeline.project();
        if let Some((_, source)) = project.locate(output) {
            self.preview.seek(source);
        }
    }

    fn stop_playback(&self) {
        self.playing.set(false);
        self.play_segment.set(None);
        self.timeline.set_playing(false);
        self.preview.pause();
    }

    fn toggle_playback(&self) {
        if self.playing.get() {
            self.stop_playback();
            return;
        }
        let project = self.timeline.project();
        if project.segments.is_empty() {
            return;
        }
        let total = project.duration();
        if total <= 0.0 {
            return;
        }
        let mut output = self.timeline.playhead();
        if output >= total - 0.01 {
            output = 0.0;
            self.timeline.set_playhead(0.0);
        }
        let Some((index, source)) = project.locate(output) else {
            return;
        };
        self.preview.seek_now(source);
        self.preview.play();
        self.playing.set(true);
        self.play_segment.set(Some(index));
        self.timeline.set_playing(true);
    }

    fn advance_playback(&self) {
        if !self.playing.get() {
            return;
        }
        let project = self.timeline.project();
        let Some(index) = self.play_segment.get() else {
            self.stop_playback();
            return;
        };
        let Some(segment) = project.segments.get(index).copied() else {
            self.stop_playback();
            return;
        };
        let source = self.preview.position();
        let ended = self.preview.is_ended() || source >= segment.end - 0.06;
        if ended {
            if index + 1 < project.segments.len() {
                let next = index + 1;
                let next_segment = project.segments[next];
                self.timeline.set_playhead(project.start_at(next));
                self.play_segment.set(Some(next));
                self.preview.seek_now(next_segment.start);
                self.preview.play();
            } else {
                self.stop_playback();
                self.timeline.set_playhead(project.duration());
            }
            return;
        }
        let output = project.source_to_output(index, source);
        self.timeline.set_playhead(output.min(project.duration()));
    }

    fn update_convert_sensitivity(&self) {
        let ready = self.media.borrow().is_some()
            && !self.busy.get()
            && !self.timeline.project().segments.is_empty();
        self.convert_button.set_sensitive(ready);
    }

    // ------------------------------------------------------------------
    // Output folder
    // ------------------------------------------------------------------

    fn effective_output_dir(&self) -> PathBuf {
        if let Some(folder) = &self.settings.borrow().output_folder {
            return paths::expand_path(folder);
        }
        paths::default_output_dir()
    }

    fn update_folder_subtitle(&self) {
        let dir = self.effective_output_dir();
        self.folder_row.set_subtitle(&paths::display_path(&dir));
    }

    fn choose_output_folder(&self) {
        let current = self.effective_output_dir();
        let _ = std::fs::create_dir_all(&current);
        let i18n = self.i18n.borrow();
        let title = i18n.t("choose_folder_title");
        let cancel = i18n.t("cancel");
        let select = i18n.t("select");
        let dialog = gtk::FileChooserDialog::new(
            Some(&title),
            Some(&self.window),
            gtk::FileChooserAction::SelectFolder,
            &[
                (&cancel, gtk::ResponseType::Cancel),
                (&select, gtk::ResponseType::Accept),
            ],
        );
        dialog.set_modal(true);
        let _ = dialog.set_current_folder(Some(&gio::File::for_path(&current)));
        drop(i18n);

        let weak = self.weak();
        dialog.connect_response(move |dialog, response| {
            let path = if response == gtk::ResponseType::Accept {
                dialog.file().and_then(|file| file.path())
            } else {
                None
            };
            dialog.close();
            let (Some(path), Some(this)) = (path, weak.upgrade()) else {
                return;
            };
            this.settings.borrow_mut().output_folder = Some(path.to_string_lossy().into_owned());
            this.save_settings();
            this.update_folder_subtitle();
        });
        dialog.present();
    }

    // ------------------------------------------------------------------
    // Converting
    // ------------------------------------------------------------------

    fn start_convert(&self) {
        if self.busy.get() {
            return;
        }
        let project = self.timeline.project();
        if project.segments.is_empty() {
            let text = self.i18n.borrow().t("no_file");
            self.toast(&text, 4);
            return;
        }

        let media = self.media.borrow();
        let Some(media) = media.as_ref() else {
            let text = self.i18n.borrow().t("no_file");
            self.toast(&text, 4);
            return;
        };

        if !ffmpeg::ffmpeg_available() {
            let text = self.i18n.borrow().t("ffmpeg_missing");
            self.toast(&text, 10);
            return;
        }

        let settings = self.settings.borrow();
        let format = settings.format;
        if format.needs_video() && !media.info.has_video() {
            let text = self.i18n.borrow().t("no_video_track");
            self.toast(&text, 5);
            return;
        }
        if format.needs_audio() && !media.info.has_audio() {
            let text = self.i18n.borrow().t("no_audio_track");
            self.toast(&text, 5);
            return;
        }
        if format == OutputFormat::Copy && project.segments.len() > 1 {
            let text = self.i18n.borrow().t("copy_multi_unsupported");
            self.toast(&text, 6);
            return;
        }
        drop(settings);

        if let Err(error) = std::fs::create_dir_all(self.effective_output_dir()) {
            let text = self
                .i18n
                .borrow()
                .tf("folder_error", &[("error", error.to_string())]);
            self.toast(&text, 6);
            return;
        }

        let stem = format!("{}-cropped", paths::file_stem(&media.path));
        let extension = format.extension(&media.path);
        let output = paths::unique_output_path(&self.effective_output_dir(), &stem, &extension);

        let job = TranscodeJob {
            input: media.path.clone(),
            output,
            format,
            quality: self.settings.borrow().quality,
            resolution: self.settings.borrow().resolution,
            // H.264 presets are only offered when a suitable encoder exists,
            // so this fallback is never used in practice.
            h264_encoder: self.codecs.h264.unwrap_or(ffmpeg::H264Encoder::X264),
            segments: project
                .segments
                .iter()
                .map(|segment| TrimSegment {
                    start: segment.start,
                    end: segment.end,
                })
                .collect(),
            has_audio: media.info.has_audio(),
            source_duration: media.info.duration,
        };

        self.preview.pause();
        self.busy.set(true);
        self.progress_box.set_visible(true);
        self.convert_button.set_visible(false);
        self.progress_bar.set_fraction(0.0);
        self.progress_percent.set_text("0%");
        self.progress_bar
            .set_tooltip_text(Some(&self.i18n.borrow().t("starting")));
        self.cancel_button.set_sensitive(true);
        self.set_controls_sensitive(false);

        let (sender, receiver) = mpsc::channel();
        *self.job_events.borrow_mut() = Some(receiver);
        match ffmpeg::start_job(job, move |event| {
            let _ = sender.send(event);
        }) {
            Ok(handle) => {
                *self.job.borrow_mut() = Some(handle);
            }
            Err(error) => {
                self.job_events.borrow_mut().take();
                self.finish_job_ui();
                let text = self
                    .i18n
                    .borrow()
                    .tf("conversion_failed", &[("error", error)]);
                self.toast(&text, 8);
            }
        }
    }

    fn cancel_job(&self) {
        if let Some(job) = self.job.borrow().as_ref() {
            job.cancel();
            self.cancel_button.set_sensitive(false);
            self.progress_percent
                .set_text(&self.i18n.borrow().t("cancelling"));
        }
    }

    fn set_controls_sensitive(&self, sensitive: bool) {
        self.file_group.set_sensitive(sensitive);
        self.output_group.set_sensitive(sensitive);
        self.timeline.widget().set_sensitive(sensitive);
        self.convert_button
            .set_sensitive(sensitive && self.media.borrow().is_some());
        if sensitive {
            self.update_output_sensitivity();
        }
    }

    fn drain_job_events(&self) {
        let events: Vec<JobEvent> = {
            let receiver = self.job_events.borrow();
            let Some(receiver) = receiver.as_ref() else {
                return;
            };
            receiver.try_iter().collect()
        };
        for event in events {
            self.handle_job_event(event);
        }
    }

    fn handle_job_event(&self, event: JobEvent) {
        match event {
            JobEvent::Progress { fraction, speed } => {
                self.progress_bar.set_fraction(fraction);
                self.progress_percent
                    .set_text(&format!("{:.0}%", fraction * 100.0));
                let text = match speed {
                    Some(speed) => self.i18n.borrow().tf("progress_speed", &[("speed", speed)]),
                    None => self.i18n.borrow().t("progress"),
                };
                self.progress_bar.set_tooltip_text(Some(&text));
            }
            JobEvent::Done(path) => {
                self.finish_job_ui();
                self.toast_saved(&path);
                if self.close_pending.get() {
                    self.window.close();
                }
            }
            JobEvent::Failed(error) => {
                self.finish_job_ui();
                let error = error.replace('\n', " · ");
                let error: String = error.chars().take(300).collect();
                let text = self
                    .i18n
                    .borrow()
                    .tf("conversion_failed", &[("error", error)]);
                self.toast(&text, 10);
                if self.close_pending.get() {
                    self.window.close();
                }
            }
            JobEvent::Cancelled => {
                self.finish_job_ui();
                let text = self.i18n.borrow().t("conversion_cancelled");
                self.toast(&text, 5);
                if self.close_pending.get() {
                    self.window.close();
                }
            }
        }
    }

    fn finish_job_ui(&self) {
        self.job.borrow_mut().take();
        self.job_events.borrow_mut().take();
        self.busy.set(false);
        self.progress_box.set_visible(false);
        self.convert_button.set_visible(true);
        self.cancel_button.set_sensitive(true);
        self.set_controls_sensitive(true);
        self.convert_button
            .set_label(&self.i18n.borrow().t("export_video"));
        self.progress_bar.set_tooltip_text(None);
        self.update_convert_sensitivity();
    }

    fn toast_saved(&self, path: &Path) {
        let filename = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let text = self
            .i18n
            .borrow()
            .tf("saved_toast", &[("filename", filename)]);
        let toast = adw::Toast::new(&text);
        toast.set_timeout(8);
        toast.set_button_label(Some(&self.i18n.borrow().t("show_file")));
        toast.set_action_name(Some("win.show-file"));
        toast.set_action_target_value(Some(&path.to_string_lossy().to_string().to_variant()));
        self.toast_overlay.add_toast(toast);
    }

    fn toast(&self, text: &str, seconds: u32) {
        let toast = adw::Toast::new(text);
        toast.set_timeout(seconds);
        self.toast_overlay.add_toast(toast);
    }

    // ------------------------------------------------------------------
    // About
    // ------------------------------------------------------------------

    fn show_about(&self) {
        let i18n = self.i18n.borrow();
        let about = gtk::AboutDialog::builder()
            .program_name(i18n.t("app_name"))
            .logo_icon_name(APP_ID)
            .version(env!("CARGO_PKG_VERSION"))
            .comments(i18n.t("about_comments"))
            .license_type(gtk::License::MitX11)
            .modal(true)
            .transient_for(&self.window)
            .build();
        about.present();
    }
}

// ----------------------------------------------------------------------
// Helpers
// ----------------------------------------------------------------------

fn apply_combo(row: &adw::ComboRow, labels: &[&str], selected: u32) {
    let model = gtk::StringList::new(labels);
    row.set_model(Some(&model));
    row.set_selected(selected);
}

fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let bytes = bytes as f64;
    if bytes >= GB {
        format!("{:.1} GB", bytes / GB)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes / MB)
    } else if bytes >= KB {
        format!("{:.0} KB", bytes / KB)
    } else {
        format!("{bytes:.0} B")
    }
}

fn reveal_in_file_manager(path: &Path) {
    let uri = gio::File::for_path(path).uri();
    let shown = gio::bus_get_sync(gio::BusType::Session, None::<&gio::Cancellable>)
        .and_then(|connection| {
            connection.call_sync(
                Some("org.freedesktop.FileManager1"),
                "/org/freedesktop/FileManager1",
                "org.freedesktop.FileManager1",
                "ShowItems",
                Some(&(vec![uri.to_string()], String::new()).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                3_000,
                None::<&gio::Cancellable>,
            )
        })
        .is_ok();
    if shown {
        return;
    }
    let folder = path.parent().unwrap_or(path);
    let _ = gio::AppInfo::launch_default_for_uri(
        &gio::File::for_path(folder).uri(),
        None::<&gio::AppLaunchContext>,
    );
}

// ----------------------------------------------------------------------
// Public entry point
// ----------------------------------------------------------------------

fn forget_main_window(window: &Rc<MainWindow>) {
    MAIN_WINDOW.with(|slot| {
        let is_current = slot
            .borrow()
            .as_ref()
            .is_some_and(|current| Rc::ptr_eq(current, window));
        if is_current {
            *slot.borrow_mut() = None;
        }
    });
}

pub fn show_main_window(app: &adw::Application, file: Option<PathBuf>) {
    if let Some(window) = MAIN_WINDOW.with(|slot| slot.borrow().clone()) {
        window.present();
        if let Some(file) = file {
            window.load_file(file);
        }
        return;
    }

    let window = MainWindow::new(app);
    MAIN_WINDOW.with(|slot| *slot.borrow_mut() = Some(window.clone()));
    window.present();
    if let Some(file) = file {
        window.load_file(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_formatting() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(2 * 1024 * 1024), "2.0 MB");
    }
}
