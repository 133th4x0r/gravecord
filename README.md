# gravecord

Personal fork of gravecord.

## Improvements from upstream `main`

Note: These may become obsolete as upstream `main` is updated.

- Fixed non-functional Server Hub channels being shown on the sidebar
- Fixed guild GIF banners not playing
- Fixed AutoMod alert cards not rendering
- Fixed being able to type in read-only channels
- Fixed avatars on the member list being blurred
- Fixed role colors not always being shown

## Development

Setup:
```
git clone https://github.com/zed-industries/zed vendor/zed
git -C vendor/zed checkout b5cd310b3b54dfc659fcc06453e6358843dfe216
git -C vendor/zed apply ../../patches/gpui.patch
```

Debug build: `cargo build -p gravecord`  
Release build: `cargo build --release -p gravecord`
