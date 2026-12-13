%global debug_package %{nil}

Name:           cropper
Version:        2.0.1
Release:        1%{?dist}
Summary:        Minimal video trimmer and converter powered by FFmpeg

License:        MIT
URL:            https://github.com/Nebugodanesser/Cropper
Source0:        %{name}-%{version}.tar.gz

BuildRequires:  cargo
BuildRequires:  rust
BuildRequires:  gcc
BuildRequires:  pkgconfig(gtk4)
BuildRequires:  pkgconfig(libadwaita-1)
BuildRequires:  pkgconfig(glib-2.0)
BuildRequires:  pkgconfig(gio-2.0)

Requires:       gtk4 >= 4.6
Requires:       libadwaita >= 1.1
Requires:       /usr/bin/ffmpeg
Requires:       /usr/bin/ffprobe
Requires:       gstreamer1-plugins-base
Requires:       gstreamer1-plugins-good
Requires:       gstreamer1-plugins-bad-free
Requires:       gstreamer1-plugin-libav
Requires:       hicolor-icon-theme
Recommends:     gstreamer1-plugin-openh264

%description
Cropper is a small, friendly video trimmer and converter for GNOME. Cut the
part you need, choose an output format, and save the result. Trimming and
conversion are powered by FFmpeg, with H.264, H.265, VP9, Matroska, GIF, MP3
and stream-copy presets. The interface follows the system light or dark theme
and is available in English, Russian, Simplified Chinese, Spanish, French and
German.

%prep
%autosetup -n %{name}-%{version}

%build
cargo build --release --locked

%install
install -Dpm755 target/release/cropper %{buildroot}%{_bindir}/cropper
install -Dpm644 data/io.github.cropper.Cropper.desktop \
    %{buildroot}%{_datadir}/applications/io.github.cropper.Cropper.desktop
install -Dpm644 data/io.github.cropper.Cropper.metainfo.xml \
    %{buildroot}%{_datadir}/metainfo/io.github.cropper.Cropper.metainfo.xml
install -Dpm644 assets/icons/scalable/apps/io.github.cropper.Cropper.svg \
    %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/io.github.cropper.Cropper.svg
install -dpm755 %{buildroot}%{_datadir}/cropper/locales
install -pm644 locales/*.toml %{buildroot}%{_datadir}/cropper/locales/

%post
update-desktop-database -q %{_datadir}/applications &>/dev/null || :
gtk-update-icon-cache -q -t -f %{_datadir}/icons/hicolor &>/dev/null || :
appstreamcli refresh-cache --force &>/dev/null || :

%postun
update-desktop-database -q %{_datadir}/applications &>/dev/null || :
gtk-update-icon-cache -q -t -f %{_datadir}/icons/hicolor &>/dev/null || :
appstreamcli refresh-cache --force &>/dev/null || :

%files
%license LICENSE
%doc README.md
%{_bindir}/cropper
%{_datadir}/applications/io.github.cropper.Cropper.desktop
%{_datadir}/metainfo/io.github.cropper.Cropper.metainfo.xml
%{_datadir}/icons/hicolor/scalable/apps/io.github.cropper.Cropper.svg
%{_datadir}/cropper/locales/*.toml

%changelog
* Sun Dec 13 2026 Nebugodanesser <nebugodanesser@users.noreply.github.com> - 2.0.1-1
- Center timeline ruler labels over their tick marks.
- Use the full available width in Fit mode without a trailing gap.
* Sat Dec 12 2026 Nebugodanesser <nebugodanesser@users.noreply.github.com> - 2.0.0-1
- Add full timeline editing with split, trim, ripple delete, reorder, undo,
  redo, zoom, and fit.
- Preview the edited sequence and export multiple segments in a single pass.
- Move export progress to the header and refine the two-column layout.
* Thu Dec 10 2026 Nebugodanesser <nebugodanesser@users.noreply.github.com> - 1.3.0-1
- Initial RPM package.
- Add Fedora support with OpenH264 fallback and FFmpeg 9 GIF fix.
