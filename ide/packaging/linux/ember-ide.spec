# Package the tested executable byte for byte. Disable debuginfo extraction,
# build ID symlinks and the distro's post-install stripping scripts.
%global debug_package %{nil}
%global _build_id_links none
%global __os_install_post %{nil}

Name:           ember-ide
Version:        %{ember_version}
Release:        1
Summary:        Native EmberCPU development environment and hardware simulator
License:        LicenseRef-Ember
URL:            https://github.com/bigclungus/ember
Source0:        Ember-linux-x64.tar.gz
ExclusiveArch:  x86_64
# RPM generates ELF dependencies. Add tools and libraries loaded at runtime.
Requires:       /usr/bin/curl, fontconfig, freetype, dejavu-sans-mono-fonts
Requires:       libX11, libwayland-client, vulkan-loader, xdg-desktop-portal, xdg-utils

%description
Edit Ember programs, simulate hardware and debug code on the EmberCPU.

%prep
%setup -q -n ember-ide

%install
install -Dm755 ember-ide %{buildroot}%{_bindir}/ember-ide
install -Dm644 us.clung.ember.ide.desktop %{buildroot}%{_datadir}/applications/us.clung.ember.ide.desktop
install -Dm644 us.clung.ember.ide.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/us.clung.ember.ide.svg
install -Dm644 README.md %{buildroot}%{_datadir}/doc/ember-ide/README.md

%files
%{_bindir}/ember-ide
%{_datadir}/applications/us.clung.ember.ide.desktop
%{_datadir}/icons/hicolor/scalable/apps/us.clung.ember.ide.svg
%{_datadir}/doc/ember-ide/
