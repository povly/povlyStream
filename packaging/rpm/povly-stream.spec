# povly-stream spec: -bin пакет из публичного артефакта релиза.
# Source0 указывает на публичный релизный репозиторий, поэтому SRPM
# собирается в COPR даже при закрытых исходниках приложения
# (публичен сам рецепт сборки — этого COPR и требует).
# Локальная проверка: packaging/rpm/build_srpm.sh
Name:           povly-stream
Version:        0.1.0
Release:        1%{?dist}
Summary:        Мультичат стримов: Twitch, YouTube, Kick, VK Video

License:        LicenseRef-Proprietary
URL:            https://github.com/povly/povly-stream-releases
Source0:        %{url}/releases/download/v%{version}/povly-stream-linux-amd64.tar.gz
# Иконки приложению не нужны как отдельные источники: они в архиве.

Requires:       libX11, libxcb, libxkbcommon, libxkbcommon-x11
# openssl: имя пакета различается между релизами (openssl-libs и т.п.);
# библиотека есть практически на любой системе — не объявляем явно.

ExclusiveArch:  x86_64

%global _description %{expand:
Готовый бинарник из релиза povly-stream: вкладки-фильтры по платформам,
родные смайлы (BTTV/7TV/FFZ + платформенные), карточки зрителей,
темы оформления. Системные пакеты всегда baseline (x86-64-v1).}

%description %{_description}

%prep
%setup -q -n povly-stream-linux-amd64

%install
install -Dm755 povly-stream %{buildroot}%{_bindir}/povly-stream
mkdir -p %{buildroot}%{_datadir}/povly-stream/themes
install -m644 themes/*.json %{buildroot}%{_datadir}/povly-stream/themes/
install -Dm644 povly-stream.desktop %{buildroot}%{_datadir}/applications/povly-stream.desktop
install -Dm644 io.github.PovlyStream.PovlyStream.metainfo.xml %{buildroot}%{_datadir}/metainfo/io.github.PovlyStream.PovlyStream.metainfo.xml
install -Dm644 povly-stream-256.png %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/povly-stream.png
install -Dm644 povly-stream-128.png %{buildroot}%{_datadir}/icons/hicolor/128x128/apps/povly-stream.png

%files
%{_bindir}/povly-stream
%{_datadir}/povly-stream/themes/
%{_datadir}/applications/povly-stream.desktop
%{_datadir}/metainfo/io.github.PovlyStream.PovlyStream.metainfo.xml
%{_datadir}/icons/hicolor/256x256/apps/povly-stream.png
%{_datadir}/icons/hicolor/128x128/apps/povly-stream.png
# Текст лицензии приложения в артефакте отсутствует (проприетарное ПО):
# spec-файл лицензируется по 0BSD, см. packaging/aur/LICENSE — README поясняет.

%changelog
* Sat Dec 19 2026 Anatoly Porshnyov <povly19995@gmail.com> - 0.1.0-1
- Initial -bin package built from public release artifacts