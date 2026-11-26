# Sử dụng

[Trang chính](../README.md) · [Bắt đầu](getting-started.md) · [Vận hành](operations.md)

Các ví dụ CLI giả định `RDOCKER_HOST` đã trỏ tới socket của daemon và `rdocker` nằm trong `PATH`. Nếu đang chạy từ repo, thay `rdocker` bằng `target/debug/rdocker`.

## Image

```sh
rdocker pull alpine
rdocker image ls --digests
rdocker image inspect alpine
rdocker tag alpine example:local
rdocker save -o example.tar example:local
rdocker rmi example:local
```

`save` xuất archive Docker có thể nạp bằng `docker load -i example.tar`. Một tên repository không có tag chọn các tag cục bộ của repository đó. `rdocker load` và push chưa hoàn tất. Pull hỗ trợ anonymous, bearer token và basic auth trong phạm vi adapter registry hiện tại. Identity-token exchange chưa hỗ trợ.

## Container

```sh
rdocker run -d --name demo --network none alpine sh -c 'echo ready; sleep 300'
rdocker ps -a
rdocker inspect demo
rdocker logs demo
rdocker stop demo
rdocker start demo
rdocker restart demo
rdocker wait demo
rdocker rm demo
```

`wait` chờ container dừng. Ví dụ sẽ chờ sau `restart` cho đến khi lệnh `sleep` hoàn tất hoặc container bị dừng từ terminal khác. `restart` hiện hỗ trợ container không tạo với `--rm`. Các thay đổi filesystem của container được giữ khi start/restart container đó.

Đối với foreground, mã thoát của tiến trình được chuyển lại CLI:

```sh
rdocker run --rm --network none alpine sh -c 'exit 7'
printf 'exit code: %s\n' "$?"
```

## Docker Compose

Cài Docker CLI và plugin Docker Compose trong Linux hoặc WSL đang chạy `rdocker`. Dùng `rdocker compose version` để kiểm tra plugin. Tính năng của project phụ thuộc engine mà `rdocker` đang kết nối.

### Docker Engine Linux

Để chạy project có mạng bridge, volume, `healthcheck` hoặc `build`, cài Docker Engine cùng plugin Compose và Buildx trong Linux hoặc distro WSL dùng cho engine. Có thể cài engine rootless và dùng Unix socket trong thư mục runtime của user. Xác minh đường dẫn socket với cấu hình daemon. [Docker Engine rootless](https://docs.docker.com/engine/security/rootless/) · [Cài Docker Compose](https://docs.docker.com/compose/install/linux/)

Ví dụ với socket rootless mặc định và plugin Buildx dùng builder của engine đang chọn:

```sh
export RDOCKER_HOST="unix://${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/docker.sock"
rdocker version
rdocker compose version
rdocker buildx version
cd /duong-dan/project
rdocker compose up -d --build --wait
rdocker compose ps
rdocker compose logs --follow
rdocker compose down
```

`--wait` đợi service chạy hoặc đạt trạng thái healthy nếu có healthcheck. Trên mạng mặc định của project, service có thể truy cập nhau bằng tên service. `down` dọn container và mạng của project và giữ named volume. Dùng `down --volumes` khi muốn xóa dữ liệu volume của project.

### Daemon Rust `rdockerd`

Compose 5.5.1 đã được kiểm thử cùng Youki 0.8.0 rootless trên WSL 2.

Tạo `compose.yaml` với `image` và `network_mode: none` trên từng service:

```yaml
services:
  worker:
    image: alpine:3
    network_mode: none
    command: [sh, -c, 'echo worker-ready; exec sleep 300']
```

Từ cùng thư mục, với `RDOCKER_HOST` trỏ tới daemon rdocker:

```sh
rdocker compose up -d --no-build --wait
rdocker compose ps
rdocker compose logs worker
rdocker compose restart worker
rdocker compose down
```

Chạy lại `up` với cấu hình cũ giữ nguyên container đang chạy. Khi cần thay container, `up -d --force-recreate --no-build` tạo container mới và khôi phục tên service. `ps`, `logs`, `start`, `stop` và `restart` có thể chọn service. `down` chỉ dọn container thuộc project được chọn.

`--wait` trong profile này kiểm tra trạng thái đang chạy. Các service tách biệt về mạng. Dùng cấu hình không có build, mount, published ports hoặc healthcheck. Attached `up` và `logs --follow` còn cần event stream của Engine.

## Desktop

Desktop có các trang **Containers**, **Images**, **Compose** và **Connection**. Chọn container để xem trạng thái, start, stop, restart hoặc đọc log. Container đã dừng có thể được xóa sau xác nhận. Trang Images cho phép pull, chạy image đã lưu hoặc xóa reference sau xác nhận. Nút **Run** tạo container detached với `--network none` và chạy shell command tùy chọn qua `/bin/sh` trong image. **Refresh** hoặc F5 cập nhật danh sách.

Để dùng Compose trong desktop:

1. Trong **Connection**, chọn distro và user có quyền dùng socket. Nhập đường dẫn socket Linux của engine vào **Unix socket** rồi chọn **Apply and connect**.
2. Trong **Compose**, nhập đường dẫn tuyệt đối tới `compose.yaml` trên Linux hoặc WSL. Trên Windows có thể dùng `/mnt/c/.../compose.yaml` khi WSL mount ổ C. Để trống tên project nếu muốn Compose tự chọn.
3. Chọn **Up** hoặc **Build & start**. Compose đọc `.env` và các đường dẫn tương đối từ thư mục của file. **Status**, **View logs**, **Stop**, **Restart** và **Down** áp dụng cho cùng file và tên project. **View logs** đọc một snapshot. Để theo dõi trực tiếp, dùng `rdocker compose logs --follow` trong terminal.

Mỗi socket trỏ tới một engine và kho tài nguyên riêng. Chuyển socket trong **Connection** cũng chuyển danh sách container và image đang hiển thị.

Nếu kết nối bị lỗi sau khi đã tải danh sách, màn hình giữ dữ liệu lần đọc thành công gần nhất và hiển thị lỗi. Sau khi sửa cấu hình, chọn **Apply and connect** để đọc lại.

## Phạm vi hỗ trợ

| Khả năng | Trạng thái |
|---|---|
| Docker CLI, API negotiation 1.40, Unix socket | Đã kiểm thử trong profile Linux |
| Pull, inspect, list, tag, rmi, save | Có trong profile hiện tại |
| Run, attach, wait, logs, stop, kill, start, restart, rm | Có trong profile `--network none`, một UID/GID map |
| Exec không tương tác | Runtime double đạt; Youki 0.8.0 rootless trên WSL 2 trả `EPERM` |
| TTY, stdin tương tác, bridge, publish port, volumes | Chưa hoàn tất |
| Compose với `network_mode: none` | `up -d`, `--wait`, `--force-recreate`, `ps`, `logs`, `start`, `stop`, `restart`, `down` đã qua kiểm thử trong profile image-only |
| Compose với bridge, volume, healthcheck, Dockerfile build và `logs --follow` | Dùng Docker Engine Linux qua socket được chọn. `rdockerd` hiện hỗ trợ profile ở dòng trên. |
| Windows named pipe bridge | Chưa hoàn tất; desktop hiện gọi CLI Linux qua WSL |

Thông tin kiểm thử và các giới hạn cụ thể được cập nhật trong [kế hoạch](superpowers/plans/2026-11-25-rdocker-engine.md).
