{
  description = "povly-stream: stream chats in one window (Twitch, YouTube, Kick, VK Video)";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      version = "REPLACE_VERSION";
      sha256 = "REPLACE_SHA256_SRI"; # SRI: sha256-<base64> (update_flake.sh подставляет)
    in {
      packages.${system}.default = pkgs.stdenv.mkDerivation {
        pname = "povly-stream";
        inherit version;
        src = pkgs.fetchurl {
          url = "https://github.com/povly/povly-stream-releases/releases/download/v${version}/povly-stream-linux-amd64.tar.gz";
          inherit sha256;
        };
        sourceRoot = "povly-stream-linux-amd64";
        nativeBuildInputs = [ pkgs.autoPatchelfHook ];
        buildInputs = with pkgs; [
          stdenv.cc.cc # glibc
          libxcb
          libxkbcommon
          libxkbcommon-x11
          openssl # tokio-tungstenite native-tls (Kick realtime)
          xorg.libX11
          libGL
        ];
        installPhase = ''
          mkdir -p $out/bin $out/share/povly-stream
          install -m755 povly-stream $out/bin/povly-stream
          cp -r themes $out/share/povly-stream/themes
        '';
        meta = {
          description = "Stream chats in one window: Twitch, YouTube, Kick, VK Video";
          platforms = [ "x86_64-linux" ];
        };
      };
    };
}

