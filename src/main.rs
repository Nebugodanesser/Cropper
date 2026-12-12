mod ffmpeg;
mod i18n;
mod paths;
mod preview;
mod settings;
mod timeline;
mod window;

use gtk::prelude::*;

use crate::window::APP_ID;

const ICON_RESOURCE_PATH: &str = "/io/github/cropper/Cropper/icons";
const CSS_RESOURCE_PATH: &str = "/io/github/cropper/Cropper/css/style.css";

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().collect();

    if let Err(error) = adw::init() {
        eprintln!("cropper: cannot initialise libadwaita: {error}");
        return glib::ExitCode::FAILURE;
    }
    if let Err(error) = gio::resources_register_include!("cropper.gresource") {
        eprintln!("cropper: cannot register resources: {error}");
        return glib::ExitCode::FAILURE;
    }

    glib::set_application_name("Cropper");
    glib::set_prgname(Some("cropper"));
    gtk::Window::set_default_icon_name(APP_ID);

    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();

    app.connect_startup(|_| {
        let Some(display) = gtk::gdk::Display::default() else {
            eprintln!("cropper: no display available");
            return;
        };

        let icon_theme = gtk::IconTheme::for_display(&display);
        icon_theme.add_resource_path(ICON_RESOURCE_PATH);

        let provider = gtk::CssProvider::new();
        provider.load_from_resource(CSS_RESOURCE_PATH);
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    });

    app.connect_command_line(|app, command_line| {
        let remote_args: Vec<String> = command_line
            .arguments()
            .into_iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect();
        let file = remote_args
            .iter()
            .skip(1)
            .find(|argument| !argument.starts_with('-'))
            .map(std::path::PathBuf::from);
        window::show_main_window(app, file);
        command_line.set_exit_status(0);
        0
    });

    app.run_with_args(&args)
}
