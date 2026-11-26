# Kiến trúc

[Trang chính](../README.md) · [Sử dụng](usage.md) · [Phát triển](development.md)

```mermaid
flowchart LR
    GUI[Desktop egui] --> Adapter[CLI adapter]
    Adapter --> CLI[rdocker]
    CLI --> DockerCLI[Docker CLI chính thức]
    DockerCLI -->|Unix socket, Engine API 1.40| API[rdockerd API]
    DockerCLI -->|Unix socket được cấu hình| Moby[Docker Engine Linux]
    API --> State[SQLite state]
    API --> Images[Image store]
    Images --> Registry[OCI registry]
    API --> Monitor[Container monitor]
    Monitor --> Youki[Youki OCI runtime]
    Youki --> Container[Linux container]
```

Trên Windows, desktop gọi `wsl.exe` với distro và user đã cấu hình, sau đó chạy `rdocker` trong Linux. `rdocker` đặt `DOCKER_HOST` cho Docker CLI. Có thể kết nối daemon Rust hoặc Docker Engine Linux bằng đường dẫn socket của daemon đó. Mỗi engine sở hữu image, container, volume và mạng của mình.

## Các thành phần

| Đường dẫn | Trách nhiệm |
|---|---|
| `crates/rdocker` | Chọn host, truyền nguyên tham số tới Docker CLI |
| `crates/rdockerd` | Tạo socket, mở state, khởi chạy HTTP server và monitor |
| `crates/engine-api` | Route Engine API, schema, luồng attach/log, vòng đời container và image |
| `crates/state` | SQLite metadata, reservation, trạng thái container và kết quả các lần thoát |
| `crates/images` | Registry, blob store, giải layer và xuất archive |
| `crates/runtime` | Resolve process từ image/request và tạo OCI bundle rootless |
| `desktop/src/engine.rs` | Interface engine và kiểu dữ liệu cho desktop |
| `desktop/src/cli.rs`, `process.rs` | Map thao tác thành CLI, chạy subprocess và giới hạn output |
| `desktop/src/app.rs`, `view/` | Điều phối tác vụ nền và giao diện |
| `desktop/src/compose.rs`, `view/compose.rs` | Xác thực file và tên project, định nghĩa thao tác Compose, hiển thị kết quả và xác nhận `down` |

## Luồng container

Create kiểm tra profile và image, đặt reservation tên trong SQLite, materialize rootfs và tạo OCI bundle. Start đánh dấu trạng thái rồi khởi chạy monitor riêng qua `rdockerd --monitor`. Monitor gọi Youki, ghi stdout/stderr và lưu kết quả thoát. API đọc state và log để phục vụ inspect, wait và logs. Start, stop, restart và remove được tuần tự hóa theo container trong daemon hiện tại.

## Trạng thái và phục hồi

Data root chứa `engine.sqlite3`, blob store và thư mục container/OCI. SQLite dùng WAL. Image blob được kiểm tra kích thước và SHA-256 trước khi công bố. Monitor giữ vòng đời container khi API daemon dừng; detached run, wait và logs sau restart daemon đã được kiểm thử trên WSL 2. Phục hồi đầy đủ mọi thao tác bị gián đoạn và restart policy vẫn thuộc kế hoạch, không coi mọi loại sự cố là đã được xử lý.

## Ranh giới desktop

`EngineClient` là hợp đồng blocking. `Dashboard` chạy một tác vụ nền tại một thời điểm và đưa kết quả về UI. Các view phát action có kiểu dữ liệu rõ ràng. `process.rs` giới hạn dữ liệu capture và thời gian chờ. Giao diện dùng `eframe`/OpenGL và bảng `egui_extras`. Tài liệu API nội bộ có thể tạo bằng lệnh trong [phát triển](development.md).

Adapter Compose dùng cùng connection với inventory. Adapter truyền file, project và subcommand thành từng đối số và chạy trong thư mục của file. Docker Compose xử lý YAML, `.env`, dependency và điều phối vòng đời. Docker Engine cung cấp bridge, DNS nội bộ, volume, healthcheck và event stream. Buildx chạy build trên builder đã cấu hình. Sau thao tác thay đổi tài nguyên, dashboard đọc lại inventory cả khi Compose báo lỗi vì project có thể đã thay đổi một phần.
