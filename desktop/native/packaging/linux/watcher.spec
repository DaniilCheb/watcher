# Built from a prebuilt binary: rpmbuild -bb --define "_sourcedir <dir>" watcher.spec
Name:           watcher
Version:        0.5.4
Release:        1%{?dist}
Summary:        See which AI agent sessions need you
License:        MIT
URL:            https://github.com/samarthdesigns/watcher
ExclusiveArch:  x86_64
# Loaded at run time, so rpm can't find them on its own.
Requires:       mesa-libEGL mesa-libGL libxkbcommon-x11 libX11-xcb libXcursor libXi libXrandr

%description
Watcher lives in the system tray and shows your Claude, Codex, Cursor and
Antigravity sessions: which ones need you, which are ready for review, and
which are still running.

%install
install -Dm755 %{_sourcedir}/watcher %{buildroot}%{_bindir}/watcher
install -Dm644 %{_sourcedir}/watcher.desktop %{buildroot}%{_datadir}/applications/watcher.desktop
install -Dm644 %{_sourcedir}/watcher.desktop %{buildroot}%{_sysconfdir}/xdg/autostart/watcher.desktop
sed -i 's/^Exec=.*/Exec=watcher/' %{buildroot}%{_sysconfdir}/xdg/autostart/watcher.desktop
install -Dm644 %{_sourcedir}/watcher-128.png %{buildroot}%{_datadir}/icons/hicolor/128x128/apps/watcher.png
install -Dm644 %{_sourcedir}/watcher-256.png %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/watcher.png

%files
%{_bindir}/watcher
%{_datadir}/applications/watcher.desktop
%config(noreplace) %{_sysconfdir}/xdg/autostart/watcher.desktop
%{_datadir}/icons/hicolor/128x128/apps/watcher.png
%{_datadir}/icons/hicolor/256x256/apps/watcher.png
