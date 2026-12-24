{
  description = "povly-stream: stream chats in one window (Twitch, YouTube, Kick, VK Video)";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      version = "0.3.0";
      sha256 = "sha256-/PIHAGNY0OA3O/cBba+Qo+W6CGgryIvPLj70tFiVTuU="; # SRI от povly-stream-linux-amd64.tar.gz v0.3.0
    in {
      packages.${system}.default = pkgs.stdenv.mkDerivation {
        pname = "povly-stream";
        inherit version;
        src = pkgs.fetchurl {
          url = "https://github.com/povly/povlyStream/releases/download/v${version}/povly-stream-linux-amd64.tar.gz";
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
          license = with pkgs.lib.licenses; [ gpl3Only ];
          homepage = "https://github.com/povly/povlyStream";
          mainProgram = "povly-stream";
        };
      };
    };
}