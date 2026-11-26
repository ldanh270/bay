# rdocker

rdocker là engine container thử nghiệm viết bằng Rust, dùng Docker CLI chính thức làm giao diện dòng lệnh và Youki làm OCI runtime. Desktop app dùng Rust, egui và kết nối tới daemon Linux qua CLI.

Desktop và CLI có thể kết nối Docker Engine Linux qua socket được chọn để chạy Compose với mạng bridge, volume, healthcheck, Dockerfile build và log trực tiếp. Trang **Compose** trong desktop quản lý các project từ file trên Linux hoặc WSL 2. [Cấu hình Docker Compose](docs/usage.md#docker-compose)

Daemon Rust `rdockerd` dùng Youki và hỗ trợ profile rootless với `--network none`. Các project Compose trên daemon này cần image có sẵn hoặc pull từ registry và phải đặt `network_mode: none` trên từng service. Xem [ma trận hỗ trợ](docs/usage.md#phạm-vi-hỗ-trợ).

## Bắt đầu

- [Cài Windows bằng Setup.exe](docs/installation.md)
- [Cài đặt và chạy Linux hoặc WSL 2](docs/getting-started.md)
- [Sử dụng CLI và desktop](docs/usage.md)
- [Chạy project Docker Compose](docs/usage.md#docker-compose)
- [Kiến trúc và luồng dữ liệu](docs/architecture.md)
- [Cấu hình, vận hành và xử lý lỗi](docs/operations.md)
- [Phát triển và kiểm thử](docs/development.md)
- [Kế hoạch và tiến độ triển khai](docs/superpowers/plans/2026-11-25-rdocker-engine.md)

Desktop Windows được build bằng `cargo build --manifest-path desktop/Cargo.toml --locked --release`. Daemon vẫn chạy trong Linux hoặc WSL 2. Hướng dẫn kết nối có trong [tài liệu desktop](docs/usage.md#desktop).
