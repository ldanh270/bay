# Cấu hình và vận hành

[Trang chính](../README.md) · [Bắt đầu](getting-started.md) · [Kiểm thử](development.md)

## Cấu hình

| Tùy chọn | Ý nghĩa |
|---|---|
| `rdockerd --socket PATH` | Socket Unix tuyệt đối của API |
| `rdockerd --data-root PATH` | Thư mục state tuyệt đối riêng cho engine |
| `RDOCKER_HOST` | Địa chỉ client, ví dụ `unix:///home/user/.local/run/rdocker/rdocker.sock` |
| `RDOCKER_YOUKI` | Đường dẫn binary Youki mà daemon và monitor gọi |
| `RDOCKER_SLIRP4NETNS` | Đường dẫn đến `slirp4netns` để bật kết nối IPv4 ra ngoài từ bridge |
| `XDG_RUNTIME_DIR` | Cơ sở socket mặc định trên Linux |
| `XDG_STATE_HOME` | Cơ sở data root mặc định |
| `RDOCKER_DESKTOP_CONNECTION` | JSON profile tùy chọn cho desktop, gồm `distro`, `user`, `client`, `docker_cli`, `socket` |

Mặc định socket Linux là `$XDG_RUNTIME_DIR/rdocker.sock`, hoặc `/run/rdocker/rdocker.sock` khi biến trống. Data root là `$XDG_STATE_HOME/rdocker`, hoặc `$HOME/.local/state/rdocker` cho user thông thường. Daemon yêu cầu thư mục socket cha và data root do user hiện tại sở hữu và không cấp quyền cho group/other. Socket tạo với quyền `0600`.

Biến `RDOCKER_YOUKI` cần được đặt trong môi trường **trước khi khởi động daemon**. Desktop gửi các trường connection qua WSL để chạy CLI Linux. Khi `RDOCKER_DESKTOP_CONNECTION` được cung cấp, profile đó áp dụng cho instance và không ghi đè cấu hình đã lưu.

Bridge mặc định hỗ trợ kết nối nội bộ theo tên service và publish cổng TCP/UDP. Để cho phép bridge kết nối IPv4 ra ngoài, cài `slirp4netns` và `iptables` trong Linux hoặc distro WSL, rồi đặt `RDOCKER_SLIRP4NETNS=/usr/bin/slirp4netns` trong môi trường của daemon. Với dịch vụ `rdocker-native.service`, thêm biến vào phần `[Service]` trong cấu hình systemd của user. Dùng `rdocker compose down` cho các project cần đổi chế độ trước khi khởi động lại daemon, sau đó chạy lại `up` để tạo bridge mới. DNS của bridge chuyển tiếp tên miền đầy đủ đến DNS IPv4 do host cấu hình. Gateway chặn truy cập trực tiếp vào loopback của host.

## Chẩn đoán

- **Không kết nối được**. Kiểm tra daemon còn chạy, socket tồn tại và `RDOCKER_HOST` hoặc trường socket của desktop trỏ đúng đường dẫn. Trong WSL, kiểm tra đúng distro và user.
- **Không tìm thấy Youki**. Kiểm tra `command -v youki` hoặc `RDOCKER_YOUKI` trong môi trường daemon.
- **Lỗi cgroup/systemd khi start**. Kiểm tra systemd user manager, cgroup v2 và quyền của user. Đọc stderr daemon và lỗi trả về CLI.
- **Lỗi không tìm thấy bridge**. Dùng tên của mạng bridge đã tạo, hoặc chọn `--network none` cho container chạy độc lập. Compose tự tạo bridge mặc định của project.
- **Exec trong rootless**. `rdockerd` mở file descriptor tới `/proc/<pid>/ns/user` của container và gọi `setns(CLONE_NEWUSER)` trước khi chạy `youki exec`, hoặc dùng `nsenter --user --net` cho container nối bridge. TTY và stdin tương tác chưa được hỗ trợ.
- **Desktop hiện dữ liệu cũ**. Xem thông báo lỗi kết nối, sửa profile rồi refresh. Dữ liệu cache là kết quả đọc gần nhất.

## Dữ liệu

Dùng data root riêng cho rdocker. Để chuyển image sang Docker Engine có thể dùng `rdocker save` và `docker load`. Chiều nạp archive vào rdocker và quy trình chuyển volume chưa hoàn tất. Không xóa data root khi daemon hoặc monitor còn hoạt động. Các bước backup, khôi phục và nâng cấp state chưa được nghiệm thu như một quy trình phát hành.
