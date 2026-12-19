# Cask шаблон для собственного tap povly/homebrew-tap.
# Файл кладётся в tap-репозиторий: Casks/povly-stream.rb
# (см. packaging/homebrew/README.md). pkg-версия и sha256 подставляются
# packaging/homebrew/publish.sh при релизе.
cask "povly-stream" do
  version "REPLACE_VERSION"
  sha256 "REPLACE_SHA256"

  url "https://github.com/povly/povly-stream-releases/releases/download/v#{version}/povly-stream-macos-arm64.tar.gz"
  name "PovlyStream"
  desc "Stream chats in one window: Twitch, YouTube, Kick, VK Video"
  homepage "https://github.com/povly/povly-stream-releases"

  # Tar.gz содержит каталог povly-stream-macos-arm64/ с бинарником.
  binary "povly-stream-macos-arm64/povly-stream"

  # Бинарник не подписан и не нотаризован: Gatekeeper блокирует первый запуск.
  caveats <<~EOS
    Бинарник не подписан: при первом запуске macOS может заблокировать его.
    Снять quarantine:
      xattr -d com.apple.quarantine #{HOMEBREW_PREFIX}/bin/povly-stream
  EOS
end

