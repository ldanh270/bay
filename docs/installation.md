# Cài rdocker Desktop trên Windows

[Trang chính](../README.md) · [Sử dụng Compose](usage.md#docker-compose) · [Phát triển](development.md)

## Cài bằng Setup.exe

1. Chạy `rdocker-setup-x64.exe` trên Windows x64 có hỗ trợ WSL 2 và kết nối Internet cho lần cài đầu.
2. Nếu Windows cần bật WSL, chấp nhận yêu cầu quyền quản trị. Nếu setup báo cần khởi động lại, khởi động lại Windows rồi chạy lại cùng file setup.
3. Chọn **Open rdocker Desktop** ở màn hình hoàn tất, hoặc mở **rdocker Desktop** từ Start Menu.
4. Vào **Compose**, chọn **Browse Windows files** hoặc nhập đường dẫn file `compose.yaml`. Với thiết lập mount ổ đĩa mặc định của WSL, `C:\project\compose.yaml` tương ứng với `/mnt/c/project/compose.yaml`. Chọn **Check project**, rồi chọn **Start services** hoặc **Build and start**.

Setup chứa desktop và client `rdocker`. Setup tải Ubuntu Base, đối chiếu SHA-256, rồi tạo distro `rdocker-engine`. Các gói Docker Engine, Compose, Buildx và phụ thuộc cần thiết được cài từ kho Ubuntu và Docker bên trong distro đó. Desktop có sẵn profile trỏ tới socket Docker rootless của user `rdocker`. Rust, Youki và NSIS chỉ liên quan đến phát triển hoặc các cách chạy engine khác. [WSL 2](https://learn.microsoft.com/windows/wsl/reference) · [Docker rootless](https://docs.docker.com/engine/security/rootless/)

Desktop giữ phiên WSL khi cửa sổ đang mở. Khi phát hiện container còn hoạt động hoặc trạng thái engine quản lý chưa được xác minh, app sẽ hỏi trước khi đóng. Sau khi đóng desktop, WSL có thể dừng distro khi không còn phiên nào dùng tới. Mở lại app sẽ khởi động engine và dùng lại dữ liệu đã lưu. [Vòng đời systemd trên WSL](https://devblogs.microsoft.com/commandline/systemd-support-is-now-available-in-wsl/)

Engine đi kèm dùng chế độ rootless tương thích WSL. Các giới hạn CPU, bộ nhớ và PID qua cgroup chưa có trong profile cài sẵn. [Giới hạn tài nguyên trong Docker rootless](https://docs.docker.com/engine/security/rootless/tips/#limiting-resources)

## Dùng lệnh rdocker trên Windows

Setup thêm `rdocker.exe` vào PATH của tài khoản Windows. Mở **rdocker PowerShell** từ Start Menu và chạy `rdocker compose up -d --build` trong thư mục dự án. Nếu dùng PowerShell, Windows Terminal hoặc VS Code đã mở trước khi cài, hãy thoát hẳn ứng dụng terminal đó rồi mở lại. CLI Windows dùng thư mục hiện tại để giải quyết các đường dẫn tương đối trong lệnh. Giữ rdocker Desktop mở khi cần chạy container nền.

Khi Setup báo chưa cập nhật được PATH, mở **rdocker PowerShell** từ Start Menu hoặc chạy `Open-rdocker-PowerShell.cmd` trong thư mục cài. Hai cách này cho phép dùng `rdocker` trong phiên PowerShell đó. Xem `setup.log` và chạy lại Setup để thử thêm PATH lần nữa.

Chạy `rdocker --help` để xem trợ giúp ngay trên Windows. `rdocker --wsl-status` kiểm tra Windows có liệt kê được các distro WSL và tìm thấy distro của rdocker hay không. Sau khi mở Desktop để khởi động engine, dùng `rdocker info` để kiểm tra Docker Engine.

## Cài lại và gỡ ứng dụng

Chạy lại setup sau khi đóng desktop. Setup dùng lại distro thuộc ứng dụng và cập nhật client. Nếu tên `rdocker-engine` đã thuộc một distro ở vị trí khác, setup báo lỗi để giữ nguyên dữ liệu của distro đó. Nếu đã lưu profile kết nối trong desktop, app tiếp tục dùng profile đã lưu.

Gỡ từ **Settings → Apps → Installed apps**. Uninstaller gỡ desktop và giữ distro cùng image, container và volume để có thể cài lại và dùng tiếp. Dữ liệu của distro mặc định nằm trong `%LOCALAPPDATA%\rdocker\engine`. Xem [lệnh xuất và gỡ distro WSL](https://learn.microsoft.com/windows/wsl/basic-commands#export-a-distribution) nếu muốn sao lưu hoặc xóa dữ liệu này.

Nếu Setup gặp lỗi, hộp thoại cho biết bước nào cần xử lý và có thể mở `setup.log` ngay. Log nằm trong thư mục cài, mặc định là `%LOCALAPPDATA%\Programs\rdocker Desktop`. Chạy lại Setup sau khi thực hiện bước khắc phục.

## Tạo file setup từ source

Máy build cần Rust x64 trên Windows cùng toolchain C tương ứng và Rust x64 trong một distro WSL dùng để build client Linux. Dùng Ubuntu 24.04 cho bản build Linux tương thích với Ubuntu Base của installer. Chạy từ root repo trong PowerShell:

```powershell
.\packaging\windows\Build-Setup.ps1 -BuildDistribution Ubuntu
```

Script build desktop và CLI Windows cùng client Linux theo lockfile, tải NSIS portable đã xác minh hash vào `target\setup-tools`, rồi tạo `target\setup\rdocker-setup-x64.exe`. Máy cài app chỉ cần file setup. Nếu đang dùng một distro QA, chọn user và đường dẫn Cargo bằng `-BuildUser` và `-LinuxCargo`. `-Offline` cần cache Cargo và archive NSIS có sẵn.

Để nghiệm thu trong Windows đã có WSL, dùng `-Qa` để build `rdocker-setup-qa-x64.exe`. Bản QA dùng distro `rdocker-installer-qa` và bỏ qua đăng ký shortcut, Apps & Features hay bật WSL. Có thể chạy silent với `/S /D=<đường-dẫn-cài-test>`.

Chạy `.\packaging\windows\Test-Setup.ps1` để kiểm tra cài đặt, phục hồi khi cập nhật PATH thất bại, trợ giúp CLI cục bộ, tìm CLI qua PATH, chạy Compose có build, cài lại giữ container, kết nối desktop sau khi khởi động lại distro và gỡ CLI khỏi PATH. Bài test dùng khóa PATH riêng trong registry và dữ liệu trong `target\setup-qa`. Distro QA được giữ để đọc log hoặc chạy lại.
