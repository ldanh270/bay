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

Cài plugin Docker Compose cho Docker CLI trong Linux hoặc WSL đang chạy `rdocker`. Dùng `rdocker compose version` để kiểm tra plugin. Compose 5.5.1 đã được kiểm thử cùng Youki 0.8.0 rootless trên WSL 2.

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

Desktop có các trang **Containers**, **Images** và **Connection**. Chọn container để xem trạng thái, start, stop, restart hoặc đọc log. Container đã dừng có thể được xóa sau xác nhận. Trang Images cho phép pull, chạy image đã lưu hoặc xóa reference sau xác nhận. Nút **Run** tạo container detached với `--network none`; shell command tùy chọn được chạy qua `/bin/sh` trong image. **Refresh** hoặc F5 cập nhật danh sách.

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
| Compose với bridge, volume, healthcheck, Dockerfile build hoặc Buildx | Chưa hoàn tất trên rdocker |
| Windows named pipe bridge | Chưa hoàn tất; desktop hiện gọi CLI Linux qua WSL |

Thông tin kiểm thử và các giới hạn cụ thể được cập nhật trong [kế hoạch](superpowers/plans/2026-11-25-rdocker-engine.md).
