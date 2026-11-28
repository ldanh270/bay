# Kiến trúc

[Trang chính](../README.md) · [Sử dụng](usage.md) · [Phát triển](development.md)

```mermaid
flowchart LR
    GUI[Desktop egui] --> Adapter[CLI adapter]
    Adapter --> CLI[rdocker]
    CLI -->|Unix socket| API[rdockerd API]
    API --> Builder[Builder Rust]
    Builder --> Images
    API --> State[SQLite state]
    API --> Images[Image store]
    Images --> Registry[OCI registry]
    API --> Monitor[Container monitor]
    Monitor --> Youki[Youki OCI runtime]
    Youki --> Container[Linux container]
```

Trên Windows, Desktop gọi `wsl.exe` với distro và user đã cấu hình, sau đó chạy `rdocker` trong Linux. CLI gửi request trực tiếp đến socket `rdockerd`. Mỗi daemon sở hữu image, container, volume và mạng trong data root của mình.

## Các thành phần

| Đường dẫn | Trách nhiệm |
|---|---|
| `crates/rdocker` | CLI và điều phối trạng thái project Compose |
| `crates/compose` | Nạp và chuẩn hóa YAML, biến môi trường và tài nguyên project |
| `crates/builder` | Đọc Dockerfile, chạy các stage và ghi image OCI |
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

Adapter Compose dùng cùng connection với inventory. Adapter truyền file, project và subcommand thành từng đối số và chạy trong thư mục của file. CLI Rust xử lý YAML, `.env`, dependency và điều phối vòng đời. `rdockerd` quản lý bridge, DNS nội bộ, volume, healthcheck và chuyển yêu cầu build sang crate `rdocker-builder`. Sau thao tác thay đổi tài nguyên, dashboard đọc lại inventory để nhận trạng thái thực tế.
