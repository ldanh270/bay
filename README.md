# rdocker

rdocker là engine container thử nghiệm viết bằng Rust, dùng Docker CLI chính thức làm giao diện dòng lệnh và Youki làm OCI runtime. Desktop app dùng Rust, egui và kết nối tới daemon Linux qua CLI.

Engine hiện hỗ trợ một profile Linux rootless giới hạn. Chạy container cần `--network none`. Docker Compose có thể triển khai project dùng image có sẵn hoặc pull từ registry, với `network_mode: none` trên từng service. Mạng bridge, publish port, volume, TTY và build chưa hoàn tất. `exec` qua Youki 0.8.0 rootless trên WSL 2 đang lỗi `EPERM`. Xem [ma trận hỗ trợ](docs/usage.md#phạm-vi-hỗ-trợ).

## Bắt đầu

- [Cài đặt và chạy Linux hoặc WSL 2](docs/getting-started.md)
- [Sử dụng CLI và desktop](docs/usage.md)
- [Chạy project Docker Compose](docs/usage.md#docker-compose)
- [Kiến trúc và luồng dữ liệu](docs/architecture.md)
- [Cấu hình, vận hành và xử lý lỗi](docs/operations.md)
- [Phát triển và kiểm thử](docs/development.md)
- [Kế hoạch và tiến độ triển khai](docs/superpowers/plans/2026-11-25-rdocker-engine.md)

Desktop Windows được build bằng `cargo build --manifest-path desktop/Cargo.toml --locked --release`. Daemon vẫn chạy trong Linux hoặc WSL 2. Hướng dẫn kết nối có trong [tài liệu desktop](docs/usage.md#desktop).
