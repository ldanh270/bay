# rdocker

rdocker là engine container Linux thử nghiệm. CLI, Desktop, bộ điều phối Compose, builder và daemon `rdockerd` dùng Rust. Daemon dùng Youki làm OCI runtime. Trên Windows, Desktop và CLI kết nối tới daemon trong WSL 2.

CLI và Desktop dùng chung engine để chạy project từ `compose.yaml` và Dockerfile. Repo hỗ trợ build nhiều stage, bind mount, named volume và mạng bridge IPv4 trong phạm vi hiện tại. [Sử dụng Compose](docs/usage.md#docker-compose)

Xem [ma trận hỗ trợ](docs/usage.md#phạm-vi-hỗ-trợ) để kiểm tra các tính năng project cần trước khi chuyển dữ liệu.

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
