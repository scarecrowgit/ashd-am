{ pkgs ? import <nixpkgs> { } }:
let
  libs = with pkgs; [
    wayland
    libxkbcommon
    vulkan-loader
    fontconfig
    freetype
    openssl
    zstd
    libx11
    libxcb
  ];
in
pkgs.mkShell {
  nativeBuildInputs = with pkgs; [ cargo rustc rustfmt clippy rust-analyzer pkg-config cmake clang mold ];
  buildInputs = libs;
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath libs;
  LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
  RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
  # GPU marketing names in the gpu box (pci.ids); the Nix package bakes the same path in.
  ASHD_AM_PCI_IDS = "${pkgs.hwdata}/share/hwdata/pci.ids";
}
