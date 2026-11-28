# Cài rdocker Desktop trên Windows

[Trang chính](../README.md) · [Sử dụng Compose](usage.md#docker-compose) · [Phát triển](development.md)

## Cài bằng Setup.exe

1. Chạy `rdocker-native-setup-x64.exe` trên Windows x64 có hỗ trợ WSL 2 và kết nối Internet cho lần cài đầu.
2. Nếu Windows cần bật WSL, chấp nhận yêu cầu quyền quản trị. Nếu setup báo cần khởi động lại, khởi động lại Windows rồi chạy lại cùng file setup.
3. Chọn **Open rdocker Desktop** ở màn hình hoàn tất, hoặc mở **rdocker Desktop Native** từ Start Menu.
4. Vào **Compose**, chọn **Browse Windows files** hoặc nhập đường dẫn file `compose.yaml`. Với thiết lập mount ổ đĩa mặc định của WSL, `C:\project\compose.yaml` tương ứng với `/mnt/c/project/compose.yaml`. Chọn **Check project**, rồi chọn **Start services** hoặc **Build and start**.

Setup chứa Desktop, CLI, daemon `rdockerd` và Youki. Nó tải Ubuntu Base, đối chiếu SHA-256, rồi tạo distro `rdocker-native`. Desktop dùng socket `/run/rdocker-native/rdocker.sock` của user `rdocker`. Distro cài `slirp4netns` và `iptables` để bridge và các bước build mặc định có thể truy cập mạng IPv4. [WSL 2](https://learn.microsoft.com/windows/wsl/reference)

Desktop giữ phiên WSL khi cửa sổ đang mở. Khi phát hiện container còn hoạt động hoặc trạng thái engine quản lý chưa được xác minh, app sẽ hỏi trước khi đóng. Sau khi đóng desktop, WSL có thể dừng distro khi không còn phiên nào dùng tới. Mở lại app sẽ khởi động engine và dùng lại dữ liệu đã lưu. [Vòng đời systemd trên WSL](https://devblogs.microsoft.com/commandline/systemd-support-is-now-available-in-wsl/)

Engine đi kèm dùng chế độ rootless tương thích WSL. Các giới hạn CPU, bộ nhớ và PID qua cgroup chưa có trong profile cài sẵn.

## Dùng lệnh rdocker trên Windows

Setup thêm `rdocker.exe` vào PATH của tài khoản Windows. Mở **rdocker PowerShell Native** từ Start Menu và chạy `rdocker compose up -d --build` trong thư mục dự án. Nếu dùng PowerShell, Windows Terminal hoặc VS Code đã mở trước khi cài, hãy thoát hẳn ứng dụng terminal đó rồi mở lại. CLI Windows dùng thư mục hiện tại để giải quyết các đường dẫn tương đối trong lệnh. Giữ rdocker Desktop mở khi cần chạy container nền.

Khi Setup báo chưa cập nhật được PATH, mở **rdocker PowerShell Native** từ Start Menu hoặc chạy `Open-rdocker-PowerShell.cmd` trong thư mục cài. Hai cách này cho phép dùng `rdocker` trong phiên PowerShell đó. Xem `setup.log` và chạy lại Setup để thử thêm PATH lần nữa.

Chạy `rdocker --help` để xem trợ giúp ngay trên Windows. `rdocker --wsl-status` kiểm tra Windows có liệt kê được các distro WSL và tìm thấy distro của rdocker hay không. Dùng `rdocker info` để kiểm tra `rdockerd`.

## Cài lại và gỡ ứng dụng

Chạy lại setup sau khi đóng Desktop. Setup dùng lại distro `rdocker-native` ở vị trí đã đăng ký. Bản cài này dùng thư mục riêng với bản cũ `rdocker-engine`. Các project và volume từ distro cũ cần được chuyển riêng.

Gỡ từ **Settings → Apps → Installed apps**. Uninstaller gỡ Desktop và giữ distro cùng image, container và volume để có thể cài lại và dùng tiếp. Dữ liệu của distro nằm trong `%LOCALAPPDATA%\rdocker\native-engine`. Xem [lệnh xuất và gỡ distro WSL](https://learn.microsoft.com/windows/wsl/basic-commands#export-a-distribution) nếu muốn sao lưu hoặc xóa dữ liệu này.

Nếu Setup gặp lỗi, hộp thoại cho biết bước nào cần xử lý và có thể mở `setup.log` ngay. Log nằm trong thư mục cài, mặc định là `%LOCALAPPDATA%\Programs\rdocker Desktop Native`. Chạy lại Setup sau khi thực hiện bước khắc phục.

## Tạo file setup từ source

Máy build cần Rust x64 trên Windows cùng toolchain C tương ứng và Rust x64 trong một distro WSL dùng để build client Linux. Dùng Ubuntu 24.04 cho bản build Linux tương thích với Ubuntu Base của installer. Chạy từ root repo trong PowerShell:

```powershell
.\packaging\windows\Build-Setup.ps1 -BuildDistribution Ubuntu
```

Script build Desktop và CLI Windows cùng CLI và daemon Linux theo lockfile, xác minh archive NSIS và Youki, rồi tạo `target\setup\rdocker-native-setup-x64.exe`. Máy cài app chỉ cần file setup. Khi build trong distro QA, chọn user và đường dẫn Cargo bằng `-BuildUser` và `-LinuxCargo`. `-Offline` cần cache Cargo và các archive đã tải. Dùng `-YoukiArchive` nếu archive Youki có sẵn ở đường dẫn khác.

Để nghiệm thu trong Windows đã có WSL, dùng `-Qa` để build `rdocker-native-setup-qa-x64.exe`. Bản QA dùng distro `rdocker-native-installer-qa` và bỏ qua đăng ký shortcut, Apps & Features hay bật WSL. Có thể chạy silent với `/S /D=<đường-dẫn-cài-test>`.

Chạy `.\packaging\windows\Test-Setup.ps1` để kiểm tra cài đặt, phục hồi khi cập nhật PATH thất bại, trợ giúp CLI cục bộ, tìm CLI qua PATH, chạy Compose có build, cài lại giữ container, kết nối desktop sau khi khởi động lại distro và gỡ CLI khỏi PATH. Bài test dùng khóa PATH riêng trong registry và dữ liệu trong `target\setup-qa`. Distro QA được giữ để đọc log hoặc chạy lại.
