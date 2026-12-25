# Build app desktop trên macOS

Hướng dẫn này dựa trên script build trong repo. Các bước chưa được chạy thử trên máy Mac.

## Cần cài trước

- Xcode, mở một lần để cài thêm thành phần và chấp nhận điều khoản
- [Homebrew](https://brew.sh)
- Khoảng 15 GB ổ đĩa trống

```sh
brew install cmake gh fnm
fnm install 24
eval "$(fnm env)" && fnm use 24
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
curl -fsSL https://bun.sh/install | bash -s "bun-v1.4.4"
```

Đóng Terminal, mở lại, rồi chạy `eval "$(fnm env)" && fnm use 24`.

## Tải mã nguồn và chạy

Đặt repo trong một thư mục riêng, vì script tải thêm thư viện giao diện vào `zed-cap` ngay bên cạnh repo.

```sh
mkdir -p ~/dev/capsoftware && cd ~/dev/capsoftware
gh auth login
gh repo clone conankiz/Cap
cd Cap
bun install
bun run dev:desktop
```

Lệnh cuối tải FFmpeg và ONNX Runtime, build rồi mở app. Theo README của Cap, lần build đầu mất khoảng 11 phút. Không cần Docker hay web server để chạy app desktop.

## Quyền trên macOS

Khi chạy từ Terminal, cấp quyền Screen Recording, Microphone và Camera cho Terminal trong System Settings > Privacy & Security, rồi mở lại Terminal.

## Kiểm tra

1. Chọn Studio Mode, quay màn hình 30 giây có mic.
2. Dừng quay, đợi trình dựng mở ra.
3. Cắt một đoạn, thêm zoom, rồi xuất MP4.
4. Mở file MP4, kiểm tra hình và tiếng khớp nhau.

## Cập nhật từ Cap gốc

```sh
git remote add upstream https://github.com/CapSoftware/Cap.git
git fetch upstream
git merge upstream/main
```
