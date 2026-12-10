PREFIX ?= /usr/local
BINDIR ?= $(PREFIX)/bin
DATADIR ?= $(PREFIX)/share
APPDIR ?= $(DATADIR)/applications
ICONDIR ?= $(DATADIR)/icons/hicolor/scalable/apps
METAINFODIR ?= $(DATADIR)/metainfo
LOCALEDIR ?= $(DATADIR)/cropper/locales

APP_ID := io.github.cropper.Cropper
BINARY := target/release/cropper
SAMPLE ?= samples/demo.mp4
SAMPLE_FONT ?= /usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf
VERSION := $(shell awk -F'"' '/^version = / {print $$2; exit}' Cargo.toml)
RPMTOP ?= $(CURDIR)/target/rpmbuild

.PHONY: all build test run sample install uninstall deb rpm clean

all: build

build:
	cargo build --release

test:
	cargo test

run: build
	./$(BINARY)

sample:
	@mkdir -p $(dir $(SAMPLE))
	ffmpeg -hide_banner -loglevel error -y \
		-f lavfi -i "gradients=size=1280x720:rate=30:c0=0x2b1055:c1=0x7597de:c2=0x11998e:c3=0xf9d423:nb_colors=4:speed=0.02" \
		-f lavfi -i "anullsrc=r=48000:cl=stereo" \
		-t 12 \
		-vf "vignette=PI/7,drawtext=fontfile=$(SAMPLE_FONT):text='Cropper':fontcolor=white@0.5:fontsize=54:x=w-tw-48:y=h-th-40" \
		-c:v libx264 -preset medium -crf 20 -pix_fmt yuv420p \
		-c:a aac -b:a 96k -shortest $(SAMPLE)

deb: build
	cargo deb

rpm:
	@mkdir -p $(RPMTOP)/SOURCES
	tar --exclude-vcs --exclude=target --exclude='*.rpm' \
		--transform 's,^\.,cropper-$(VERSION),' \
		-czf $(RPMTOP)/SOURCES/cropper-$(VERSION).tar.gz .
	rpmbuild --define "_topdir $(RPMTOP)" -ba packaging/rpm/cropper.spec
	@echo "RPMs are in $(RPMTOP)/RPMS/ and $(RPMTOP)/SRPMS/"

install:
	@test -x $(BINARY) || { echo "error: $(BINARY) not found; run 'make build' first" >&2; exit 1; }
	install -Dm755 $(BINARY) $(DESTDIR)$(BINDIR)/cropper
	install -Dm644 data/$(APP_ID).desktop $(DESTDIR)$(APPDIR)/$(APP_ID).desktop
	install -Dm644 data/$(APP_ID).metainfo.xml $(DESTDIR)$(METAINFODIR)/$(APP_ID).metainfo.xml
	install -Dm644 assets/icons/scalable/apps/$(APP_ID).svg $(DESTDIR)$(ICONDIR)/$(APP_ID).svg
	install -Dm644 locales/en.toml $(DESTDIR)$(LOCALEDIR)/en.toml
	install -Dm644 locales/ru.toml $(DESTDIR)$(LOCALEDIR)/ru.toml
	install -Dm644 locales/zh_CN.toml $(DESTDIR)$(LOCALEDIR)/zh_CN.toml
	install -Dm644 locales/es.toml $(DESTDIR)$(LOCALEDIR)/es.toml
	install -Dm644 locales/fr.toml $(DESTDIR)$(LOCALEDIR)/fr.toml
	install -Dm644 locales/de.toml $(DESTDIR)$(LOCALEDIR)/de.toml
	-gtk-update-icon-cache -qtf $(DESTDIR)$(DATADIR)/icons/hicolor 2>/dev/null || true
	-update-desktop-database $(DESTDIR)$(APPDIR) 2>/dev/null || true
	-appstreamcli refresh-cache --force 2>/dev/null || true

uninstall:
	rm -f $(DESTDIR)$(BINDIR)/cropper
	rm -f $(DESTDIR)$(APPDIR)/$(APP_ID).desktop
	rm -f $(DESTDIR)$(METAINFODIR)/$(APP_ID).metainfo.xml
	rm -f $(DESTDIR)$(ICONDIR)/$(APP_ID).svg
	rm -rf $(DESTDIR)$(LOCALEDIR)
	# Refresh the cache after removing the icon; a stale cache would keep
	# pointing at the deleted SVG and hide the icon from the system theme.
	-gtk-update-icon-cache -qtf $(DESTDIR)$(DATADIR)/icons/hicolor 2>/dev/null || true
	-update-desktop-database $(DESTDIR)$(APPDIR) 2>/dev/null || true
	-appstreamcli refresh-cache --force 2>/dev/null || true

clean:
	cargo clean
