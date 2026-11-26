# Bắt đầu với rdocker

[Trang chính](../README.md) · [Sử dụng](usage.md) · [Vận hành](operations.md)

Để cài desktop trên Windows và tự chuẩn bị engine cho Compose, xem [cài bằng Setup.exe](installation.md). Tài liệu này hướng dẫn build từ source và cấu hình engine trực tiếp.

## Yêu cầu

Các bước dưới đây cài daemon Rust `rdockerd`. Nếu mục tiêu là chạy project Compose có bridge, volume hoặc Dockerfile build, làm theo [hướng dẫn kết nối Docker Engine Linux](usage.md#docker-engine-linux). Desktop dùng cùng client `rdocker` với cả hai engine.

- Linux amd64 với user namespaces và cgroup v2. WSL 2 là môi trường kiểm thử riêng.
- Rust và Cargo hỗ trợ edition 2024, Docker CLI và Youki trong `PATH`. Có thể chỉ định đường dẫn bằng các biến môi trường trong [cấu hình](operations.md#cấu-hình).
- Với Youki rootless, cần user systemd manager và cấu hình cgroup phù hợp. Khởi động daemon bằng cùng tài khoản sẽ chạy container.
- Windows desktop cần WSL 2 và bản build `rdocker`, `rdockerd`, Docker CLI, Youki **bên trong distro Linux**. Named pipe bridge của CLI Windows chưa hoàn tất.

Môi trường đã nghiệm thu trước đây gồm Ubuntu 24.04.5 trên WSL 2, Youki 0.8.0, Docker CLI 29.8.2 và systemd user manager. Phiên bản khác cần được kiểm thử trong môi trường của bạn.

## Build và khởi động

Trong terminal Linux hoặc WSL tại thư mục repo, chạy:

```sh
cargo build --workspace --locked
mkdir -p "$HOME/.local/state/rdocker-demo" "$HOME/.local/run/rdocker-demo"
chmod 700 "$HOME/.local/state/rdocker-demo" "$HOME/.local/run/rdocker-demo"
export RDOCKER_HOST="unix://$HOME/.local/run/rdocker-demo/rdocker.sock"
target/debug/rdockerd --socket "$HOME/.local/run/rdocker-demo/rdocker.sock" \
  --data-root "$HOME/.local/state/rdocker-demo"
```

Giữ terminal này mở. Trong terminal Linux thứ hai, tại cùng repo và cùng user:

```sh
export RDOCKER_HOST="unix://$HOME/.local/run/rdocker-demo/rdocker.sock"
target/debug/rdocker version
target/debug/rdocker info
target/debug/rdocker pull alpine
target/debug/rdocker run --rm --network none alpine sh -c 'echo hello from rdocker'
```

Docker CLI và Youki phải có thể chạy bởi user khởi động daemon. Xem [vận hành](operations.md) nếu daemon hoặc runtime không khởi động.

## Chạy desktop Windows

Trong PowerShell tại repo:

```powershell
cargo build --manifest-path desktop/Cargo.toml --locked --release
.\desktop\target\release\rdocker-desktop.exe
```

Trong **Connection**, nhập tên distro WSL và user đang chạy daemon. Nhập đường dẫn Linux tuyệt đối tới `target/debug/rdocker` nếu lệnh chưa nằm trong `PATH` của distro. Điền đường dẫn socket Linux đã dùng ở trên và đường dẫn Docker CLI Linux nếu cần, sau đó chọn **Apply and connect**. Desktop lưu cấu hình cục bộ. Đường dẫn Windows không thể thay cho đường dẫn Linux trong các trường này.

Nếu dùng Docker Engine Linux, đặt **Unix socket** theo socket của Docker Engine. Sau khi kết nối, mở trang **Compose** để chọn file và quản lý stack.

## Dừng daemon

Nhấn Ctrl+C trong terminal daemon. Metadata nằm trong data root đã chọn và được dùng lại khi daemon khởi động lại. Xem [kiến trúc](architecture.md#trạng-thái-và-phục-hồi) để hiểu phạm vi phục hồi hiện tại.
