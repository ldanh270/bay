# Cài rdocker Desktop trên Windows

[Trang chính](../README.md) · [Sử dụng Compose](usage.md#docker-compose) · [Phát triển](development.md)

## Cài bằng Setup.exe

1. Chạy `rdocker-setup-x64.exe` trên Windows x64 có hỗ trợ WSL 2 và kết nối Internet cho lần cài đầu.
2. Nếu Windows cần bật WSL, chấp nhận yêu cầu quyền quản trị. Nếu setup báo cần khởi động lại, khởi động lại Windows rồi chạy lại cùng file setup.
3. Chọn **Open rdocker Desktop** ở màn hình hoàn tất, hoặc mở **rdocker Desktop** từ Start Menu.
4. Vào **Compose**, nhập đường dẫn Linux của file `compose.yaml`. Ví dụ, file `C:\project\compose.yaml` trong Windows tương ứng với `/mnt/c/project/compose.yaml` trong WSL. Chọn **Up** hoặc **Build & start**.

Setup chứa desktop và client `rdocker`. Setup tải Ubuntu Base, đối chiếu SHA-256, rồi tạo distro `rdocker-engine`. Các gói Docker Engine, Compose, Buildx và phụ thuộc cần thiết được cài từ kho Ubuntu và Docker bên trong distro đó. Desktop có sẵn profile trỏ tới socket Docker rootless của user `rdocker`. Rust, Youki và NSIS chỉ liên quan đến phát triển hoặc các cách chạy engine khác. [WSL 2](https://learn.microsoft.com/windows/wsl/reference) · [Docker rootless](https://docs.docker.com/engine/security/rootless/)

Desktop giữ phiên WSL khi cửa sổ đang mở. Sau khi đóng desktop, WSL có thể dừng distro khi không còn phiên nào dùng tới. Mở lại app sẽ khởi động engine và dùng lại dữ liệu đã lưu. [Vòng đời systemd trên WSL](https://devblogs.microsoft.com/commandline/systemd-support-is-now-available-in-wsl/)

Engine đi kèm dùng chế độ rootless tương thích WSL. Các giới hạn CPU, bộ nhớ và PID qua cgroup chưa có trong profile cài sẵn. [Giới hạn tài nguyên trong Docker rootless](https://docs.docker.com/engine/security/rootless/tips/#limiting-resources)

## Cài lại và gỡ ứng dụng

Chạy lại setup sau khi đóng desktop. Setup dùng lại distro thuộc ứng dụng và cập nhật client. Nếu tên `rdocker-engine` đã thuộc một distro ở vị trí khác, setup báo lỗi để giữ nguyên dữ liệu của distro đó. Nếu đã lưu profile kết nối trong desktop, app tiếp tục dùng profile đã lưu.

Gỡ từ **Settings → Apps → Installed apps**. Uninstaller gỡ desktop và giữ distro cùng image, container và volume để có thể cài lại và dùng tiếp. Dữ liệu của distro mặc định nằm trong `%LOCALAPPDATA%\rdocker\engine`. Xem [lệnh xuất và gỡ distro WSL](https://learn.microsoft.com/windows/wsl/basic-commands#export-a-distribution) nếu muốn sao lưu hoặc xóa dữ liệu này.

Nếu setup gặp lỗi, xem `setup.log` trong thư mục cài, mặc định là `%LOCALAPPDATA%\Programs\rdocker Desktop`. Setup có thể chạy lại sau khi xử lý lỗi mạng hoặc yêu cầu khởi động lại.

## Tạo file setup từ source

Máy build cần Rust x64 trên Windows cùng toolchain C tương ứng và Rust x64 trong một distro WSL dùng để build client Linux. Dùng Ubuntu 24.04 cho bản build Linux tương thích với Ubuntu Base của installer. Chạy từ root repo trong PowerShell:

```powershell
.\packaging\windows\Build-Setup.ps1 -BuildDistribution Ubuntu
```

Script build cả hai binary theo lockfile, tải NSIS portable đã xác minh hash vào `target\setup-tools`, rồi tạo `target\setup\rdocker-setup-x64.exe`. Máy cài app chỉ cần file setup. Nếu đang dùng một distro QA, chọn user và đường dẫn Cargo bằng `-BuildUser` và `-LinuxCargo`. `-Offline` cần cache Cargo và archive NSIS có sẵn.

Để nghiệm thu trong Windows đã có WSL, dùng `-Qa` để build `rdocker-setup-qa-x64.exe`. Bản QA dùng distro `rdocker-installer-qa` và bỏ qua đăng ký shortcut, Apps & Features hay bật WSL. Có thể chạy silent với `/S /D=<đường-dẫn-cài-test>`.

Chạy `.\packaging\windows\Test-Setup.ps1` để kiểm tra cài đặt, khởi động Compose có build, cài lại giữ container và kết nối desktop sau khi khởi động lại distro. Bài test dùng dữ liệu trong `target\setup-qa` và giữ distro QA để đọc log hoặc chạy lại.
