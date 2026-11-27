# Phát triển và kiểm thử

[Trang chính](../README.md) · [Kiến trúc](architecture.md) · [Kế hoạch](superpowers/plans/2026-11-25-rdocker-engine.md)

Repo có hai Cargo workspace với lockfile riêng. Engine chạy container trên Linux; desktop có thể build trên Windows. Từ root repo:

```sh
cargo build --workspace --locked
cargo test --workspace --locked
cargo fmt --all -- --check
cargo test --manifest-path desktop/Cargo.toml --locked
cargo clippy --manifest-path desktop/Cargo.toml --locked --all-targets -- -D warnings
cargo doc --manifest-path desktop/Cargo.toml --locked --no-deps --document-private-items
```

Desktop tests có bài render egui headless, không cần mở cửa sổ. Rustdoc tạo trong `desktop/target/doc/rdocker_desktop/`.

Trên Windows, `cargo run --manifest-path desktop/Cargo.toml --locked` có thể đọc cấu hình engine do Setup tạo tại thư mục cài mặc định. Để test trên engine riêng, chỉ định profile test bằng `RDOCKER_DESKTOP_CONNECTION`.

Đặt `RDOCKER_DESKTOP_STORAGE` thành đường dẫn tuyệt đối tới file trạng thái trong thư mục QA để phiên Desktop kiểm thử dùng riêng kích thước cửa sổ, profile đã lưu và các tùy chọn UI.

Quy trình tạo và cài file Windows `Setup.exe` nằm trong [tài liệu cài đặt](installation.md#tạo-file-setup-từ-source).

## Tích hợp Linux

Các script tạo state và socket tạm, khởi chạy daemon rồi dọn fixture. Cần Docker CLI Linux trong `PATH` hoặc `RDOCKER_DOCKER_CLI`. Từ root repo sau khi build:

```sh
sh tests/compat/engine-unix.sh
export RDOCKER_TEST_IMAGE='alpine@sha256:be2656061b536c1883c4034790e21d0a09c5aaaf51968b89368a3c0371ea2c9a'
RDOCKER_TEST_EXPORT=1 sh tests/compat/engine-unix.sh
RDOCKER_TEST_STOP=1 RDOCKER_TEST_CONTAINER_RESTART=1 RDOCKER_TEST_RESTART=1 sh tests/compat/run-unix.sh
sh tests/compat/compose-unix.sh
```

`engine-unix.sh` kiểm tra socket, version, info và engine ID qua restart. Khi có `RDOCKER_TEST_IMAGE`, script pull và kiểm tra image. `RDOCKER_TEST_EXPORT=1` cần Python 3 và kiểm tra archive, tag và lỗi image thiếu. `run-unix.sh` cần image theo digest, Youki và rootless cgroup setup phù hợp.

Các cờ bổ sung của `run-unix.sh` gồm `RDOCKER_TEST_EXEC=1` để thử exec, `RDOCKER_TEST_START_FAILURE=1` để kiểm tra lỗi startup dự kiến, và `RDOCKER_TEST_FIXTURE_FAILURE=1` khi dùng runtime double `tests/compat/youki-fixture.sh`. Runtime double không chạy tiến trình trong OCI container.

`compose-unix.sh` cần plugin Docker Compose và Youki thật. Bài test chạy hai project trên một daemon tạm, kiểm tra chọn đúng service, chạy lại `up` giữ nguyên ID, recreate khôi phục tên chuẩn và `down` giữ nguyên project còn lại.

### Kiểm thử Compose với Docker Engine Linux

Đường thử nghiệm Rust đọc cấu hình Compose ngay trên máy đang chạy CLI. Trong PowerShell, bật bằng `$env:RDOCKER_NATIVE_COMPOSE = '1'` và chạy `rdocker compose -f compose.yaml config --format json`. Có thể dùng `config --services` và `config --profiles`. Đường này hỗ trợ các fixture cục bộ trong bài kiểm thử bên dưới. Nó báo lỗi cho `extends`, `env_file`, tag YAML `!reset`/`!override` và include dạng dài. Các lệnh quản lý project và build tiếp tục dùng backend hiện tại.

So sánh mô hình cấu hình với Docker Compose 5.5.1. Bài kiểm thử cấu hình chạy được khi Docker daemon đang tắt.

```powershell
cargo build --locked -p rdocker
$env:RDOCKER_NATIVE_COMPOSE = '1'
python tests/compat/smoke.py --level config --client target/debug/rdocker.exe --reference-client docker
```

Chạy trong Linux hoặc distro WSL kiểm thử với Docker Engine, Compose và Buildx. Dùng một daemon hoặc socket dành cho kiểm thử. Thay `RDOCKER_HOST` bằng socket cần kiểm tra và chạy từ root repo:

```sh
export RDOCKER_HOST=unix:///path/to/test/docker.sock
target/debug/rdocker pull "$RDOCKER_TEST_IMAGE"
python3 tests/compat/smoke.py --client target/debug/rdocker --level build
```

Bài test kiểm tra merge và nội suy cấu hình, DNS và HTTP giữa hai service trên bridge, healthcheck, `exec`, `logs --follow`, dữ liệu volume qua `down` và `up`, xóa volume thuộc project và chạy image từ Dockerfile nhiều stage. Script dùng tên project riêng và dọn tài nguyên đã tạo.

Desktop có test adapter thực tế dùng chung fixture `tests/compat/compose/build.yaml`. Đặt `RDOCKER_DESKTOP_CONNECTION` thành JSON của profile test và `RDOCKER_TEST_COMPOSE_FILE` thành đường dẫn Linux tuyệt đối tới fixture. Trên Windows, profile phải chọn distro test có plugin và socket đã cấu hình. Chạy từ root repo:

```sh
cargo test --manifest-path desktop/Cargo.toml --locked compose_through_desktop_adapter -- --ignored
```

Test dùng cùng adapter với cửa sổ desktop để build và khởi chạy project, đọc trạng thái và log, restart, stop và down. Engine test có thể giữ lại image build cho đến khi được dọn.

Benchmark trong `tests/bench/run.py` nhận client, image, số warmup và samples. Xem `python tests/bench/run.py --help` để chọn tham số. So sánh phải dùng cùng host, image digest và điều kiện runtime.
