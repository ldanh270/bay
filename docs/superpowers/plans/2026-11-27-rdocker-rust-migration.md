# Kế hoạch triển khai rdocker thuần Rust

> Người triển khai dùng `superpowers:executing-plans` khi thực hiện trực tiếp, hoặc `superpowers:subagent-driven-development` khi chia việc cho các agent. Mỗi mục có thể kiểm thử độc lập trước khi tích hợp vào giai đoạn tiếp theo.

**Mục tiêu** — Chạy các project Linux từ Compose YAML và Dockerfile gốc bằng `rdocker`, giữ hành vi Docker quan sát được, đồng thời giảm độ trễ và RAM theo benchmark.

**Kiến trúc** — CLI và Desktop dùng cùng đường thực thi Rust. Compose nạp mô hình, quan sát trạng thái và lập kế hoạch thao tác. `rdockerd` thi hành qua các thành phần quản lý container, mạng, volume, image và builder. Builder xuất image về kho OCI hiện có, runtime chạy qua Youki.

**Nền tảng** — Rust edition 2024, các crate hiện có với Axum/Tokio, SQLite, kho OCI, OCI runtime Youki. Môi trường nghiệm thu ban đầu là Linux x86_64 và bộ cài Windows x64 dùng WSL 2. Thiết kế và hợp đồng nằm trong tài liệu này.

## Ràng buộc chung

- Mốc hành vi Compose là **Docker Compose 5.5.1**. Phase 0 ghi chính xác phiên bản và digest của Docker Engine, Buildx, BuildKit, image và môi trường tham chiếu. So sánh theo nền tảng và profile tương ứng.
- Tương thích bao gồm tên file mặc định và tên cũ, thứ tự nạp file, giá trị mặc định, lựa chọn service, trạng thái, tác động lên dữ liệu, mã thoát, output có cấu trúc và thứ tự sự kiện mà client quan sát được. Log tiến độ được tự do định dạng khi client không dựa vào nó.
- CLI, điều phối, daemon, builder và các thành phần tiến trình do rdocker cung cấp dùng Rust. Docker CLI, Compose plugin, Buildx, dockerd, containerd và BuildKit chỉ có mặt trong môi trường tham chiếu. Linux, WSL 2 và lệnh bên trong image như `sh`, `apt-get` hay PHP thuộc môi trường chạy workload.
- Dùng `rdockerd`, StateStore SQLite, kho image OCI và Youki hiện có. Giữ ranh giới socket/API hiện có, thêm capability hoặc route cần thiết cho lệnh thực tế. Docker Engine API và Buildx giao thức bên ngoài có thể được kiểm thử tương thích riêng khi có khách hàng cần chúng.
- Chuẩn hóa mô hình và giữ cách Compose tham chiếu xử lý trường chỉ có giá trị khai báo, trường được bỏ qua và trường bị từ chối. Nếu rdocker còn thiếu một capability mà thao tác thực sự cần, báo tên trường, service và vị trí file trước khi thay đổi tài nguyên của project. Với tính năng đã hỗ trợ, giữ cả hành vi khi thao tác thất bại giữa chừng theo Docker tham chiếu.
- Profile bộ cài WSL 2 dùng rootless. Capability phụ thuộc kernel, driver hay quyền chạy phải được kiểm thử ở đúng profile. Mỗi máy nghiệm thu dùng project, socket và data root cô lập.
- Mỗi giai đoạn có bộ kiểm thử đi từ fixture thất bại, qua triển khai tối thiểu, tới chạy lại unit và integration. Runtime và packaging chỉ được chuyển mặc định ở Phase 7 sau khi đạt các mốc tương thích và hiệu năng.

## Thiết kế SOLID và pattern

| Nguyên tắc hoặc pattern | Áp dụng vào rdocker | Bằng chứng khi review |
|---|---|---|
| **SRP · Single Responsibility** | Loader đọc và chuẩn hóa. Planner quyết định. Executor điều phối tác vụ. Daemon sở hữu side effect và trạng thái. Builder tạo image. | Đổi quy tắc merge YAML không cần sửa daemon. Đổi cache không cần sửa planner Compose. |
| **OCP · Open/Closed** | Mỗi driver thực sự cần thiết có adapter riêng, ví dụ snapshot tối ưu theo filesystem và nguồn image OCI. Lệnh Compose tái sử dụng mô hình và planner chung. | Thêm backend snapshot đi qua cùng bộ hợp đồng. Không mở rộng nhánh điều kiện theo platform ở mọi caller. |
| **LSP · Liskov Substitution** | Adapter thật và fake chạy chung bộ contract test. Cùng tài nguyên và thao tác phải giữ quy tắc về lỗi, timeout, retry và hủy. | Fake model resources và lỗi có thật. Test parity tiếp tục chạy với daemon và Youki thật. |
| **ISP · Interface Segregation** | Planner dùng snapshot đọc thuần. Executor chỉ phụ thuộc các giao diện cần dùng như kiểm tra trạng thái, thi hành thao tác và đợi dependency. CLI và Desktop dùng lại hợp đồng engine hiện có. | `config` chạy offline. Test planner không cần socket, SQLite hay tiến trình phụ. |
| **DIP · Dependency Inversion** | `rdocker-compose` định nghĩa hợp đồng mà planner và executor tiêu thụ. CLI lắp adapter socket. Daemon lắp state store, runtime và image store tại điểm khởi tạo. | Engine/API không phụ thuộc CLI hoặc parser Compose. Các adapter nằm ở biên thực thi. |
| **Adapter + Dependency Injection** | Chuyển kiểu Compose đã chuẩn hóa thành request engine, ghép adapter thật ở CLI. Desktop tiếp tục dùng `EngineClient` và gọi cùng backend. | Chạy một fixture qua CLI và Desktop cho cùng kết quả và đích kết nối. |
| **Reconciliation + State Machine** | So sánh trạng thái mong muốn với trạng thái quan sát được. Sinh danh sách thao tác có dependency. Lưu intent cho thao tác engine nhiều bước và phục hồi từ trạng thái thực tế. | Hai lần `up` giống nhau giữ nguyên container. Restart daemon giữa thao tác không tạo bản sao hoặc xóa resource của lần chạy khác. |
| **Repository + Strategy** | Giữ truy cập SQLite sau API StateStore hiện có. Snapshot và cache dùng strategy có contract chung khi có nhiều backend thật. | Thao tác trạng thái có transaction khi cần. Backend snapshot cho kết quả rootfs tương đương. |

Giữ kiểu dữ liệu thuần và hàm thuần ở loader, planner và bước lập đồ thị build. Dùng trait ở ranh giới I/O hoặc nơi có nhiều triển khai được kiểm thử. Giữ các bước xử lý dưới dạng enum và dữ liệu có kiểu khi chúng chia sẻ cùng đường thực thi.

```mermaid
flowchart LR
    Desktop --> CLI[rdocker CLI]
    CLI --> Loader[Compose loader]
    Loader --> Planner[Compose planner]
    Planner --> Executor[Compose executor]
    Executor --> Socket[Adapter socket Rust]
    CLI --> Socket
    Socket --> Engine[rdockerd]
    Engine --> State[SQLite state]
    Engine --> OCI[Image store OCI]
    Engine --> Runtime[Runtime Linux và Youki]
    Engine --> Builder[Builder Rust]
    Builder --> OCI
    Builder --> Runtime
```

## Điểm review xuyên suốt

| Tình huống dễ sai | Test bắt buộc |
|---|---|
| Có `.env` khác ở thư mục gọi CLI và thư mục project, hoặc biến rỗng khác biến thiếu | Phase 1 so sánh output và mã thoát với fixture đa thư mục, `${X-default}` và `${X:-default}`. |
| Hai `up` hoặc `up` và `down` chạy đồng thời, hoặc daemon tắt sau khi giữ tên/cổng | Phase 2 và 3 kiểm tra khóa project, thao tác dùng kế hoạch cũ, reservation và lần retry. |
| Thiếu volume `external`, hoặc chạy `down -v` khi volume này đang dùng | Phase 2 và 3 kiểm tra lỗi preflight và dữ liệu ngoài quyền sở hữu của project. |
| Build bị hủy, hai build chung tag, thay secret hoặc source trong context | Phase 4 kiểm tra image cũ vẫn resolve, ảnh hưởng cache giống tham chiếu và secret không xuất hiện trong artifact. |
| Rollback sau khi database đã nhận ghi ở backend mới | Phase 7 chạy backup/restore hai chiều với dữ liệu test có checksum và giao dịch mới. |

## Bản đồ file và hợp đồng

| Vị trí | Trách nhiệm sau migration |
|---|---|
| `crates/compose/src/{project,load,interpolate,merge}.rs` | `LoadRequest`, mô hình `Project`, discovery, `.env`, schema và chuẩn hóa Compose. |
| `crates/compose/src/{plan,execute}.rs` | `ObservedProject`, `Operation`, `Plan`, lập kế hoạch và thi hành các lệnh Compose. |
| `crates/rdocker/src/{main,windows,native,engine_client}.rs` | Parse CLI, điều hướng Windows/WSL, hiển thị, client API Rust và tham số tương thích. |
| `crates/engine-api/src/{containers,networks,volumes,events,build,projects}` | Endpoint, vòng đời, khóa điều phối project, quyền sở hữu tài nguyên, kiểm tra capability và xử lý lỗi thực thi. |
| `crates/runtime/src/{bundle,network}.rs`, `crates/state/src/` | Thi hành cấu hình OCI/network, reservation, trạng thái và phục hồi trong SQLite. |
| `crates/builder/src/{frontend,graph,solve,result}.rs` | Dockerfile/context, đồ thị build, worker/cache, kết quả OCI. |
| `crates/images/src/` | Registry, layer, blob, snapshot, import, export và publish tag. |
| `desktop/src/{cli,compose,engine}.rs`, `packaging/windows/` | Dùng đường CLI Rust, WSL/bootstrap dịch vụ, nâng cấp và rollback. |
| `tests/compat/`, `tests/bench/` | Fixture đa project, chạy đối chiếu trên hai stack, đo throughput, độ trễ và bộ nhớ. |

Hợp đồng khởi đầu dưới đây nằm trong crate sở hữu trách nhiệm tương ứng. Dùng kiểu lỗi có ngữ cảnh và giữ `Operation` dưới dạng enum có dữ liệu cụ thể.

```rust
// crates/compose/src/load.rs
pub fn load_project(request: &LoadRequest) -> Result<Project, LoadError>;

// crates/compose/src/plan.rs
pub fn plan(
    project: &Project,
    observed: &ObservedProject,
    operation: &Operation,
) -> Result<Plan, PlanError>;

// crates/builder/src/frontend.rs
pub fn compile(request: &BuildRequest) -> Result<BuildGraph, BuildError>;
```

`LoadRequest` mang file đã chọn, thư mục làm việc, nguồn biến môi trường, tên project và profile. `ObservedProject` mang tài nguyên nhận diện theo nhãn sở hữu và trạng thái tại thời điểm nạp. `Plan` mang các bước cùng dependency và điều kiện chờ. `BuildRequest` mang context, Dockerfile, đích stage, platform và tùy chọn build. `BuildGraph` gắn dependency với lệnh, đầu vào tệp và metadata cần để xác định cache. Các hợp đồng mới không dùng payload HTTP tùy ý làm kiểu dữ liệu miền.

## Phase 0 · Chốt tham chiếu và baseline

**Phụ thuộc** — Repo hiện có. **Đầu ra** — Phiên bản ghim, fixture nhiều project và phép đo lặp lại được.

- [ ] Ghim Compose 5.5.1 và ghi phiên bản Engine, Buildx, BuildKit, Youki, distro/kernel, mode rootless, kiến trúc, filesystem và image digest vào manifest của `tests/compat/`. Ghi cả version thực tế vào mỗi kết quả test.
- [ ] Mở rộng `tests/compat/smoke.py` để chạy cùng fixture trên hai client. Ghi `config --format json`, output có cấu trúc của `ps`/`inspect`, exit code và event khi cần. Chuẩn hóa ID, PID, thời điểm và port ngẫu nhiên, giữ tên, nhãn, thứ tự dependency và exit code. Fixture dùng secret giả lập. Kết quả thu từ project bên ngoài phải loại giá trị nhạy cảm trước khi ghi.
- [ ] Thêm fixture sạch từ bốn nhóm độc lập · web + DB có bind/volume ngoài, override/include/profiles, multi-stage build, và project chạy nền có healthcheck/scale/logs/exec. Tái sử dụng fixture `tests/compat/compose/` và nghiệm thu thêm repo PHP + MySQL bằng YAML/Dockerfile gốc với dữ liệu test.
- [ ] Dùng `tests/bench/run.py` cho `run --rm` có image cache. Bổ sung workload cho `compose config`, `up --wait`, `up` lần hai, build lạnh/ấm, pull lạnh/ấm và RAM idle/1/10/50 container. Mỗi lượt warm latency có 10 warmup và 100 quan sát, cold build có tối thiểu 10 lượt độc lập trên cache test đã reset. Lấy peak memory trong build và PSS ổn định khi idle/chạy container.

**Nghiệm thu** — Kết quả tham chiếu có thể tái tạo trên Docker bằng socket test riêng. `docker compose config` của ba fixture đã chạy qua bằng Compose 5.5.1. Chạy toàn bộ engine và benchmark vẫn cần Docker/WSL test khả dụng. Số đo cũ trong repo khác cấu hình build và số lần chạy, nên dùng làm bối cảnh.

## Phase 1 · Nạp Compose bằng Rust

**Phụ thuộc** — Phase 0 cho baseline cấu hình. **Đầu ra** — `rdocker compose config` hoạt động offline với file và include cục bộ, trả cùng mô hình chuẩn hóa.

- [ ] Tạo crate `crates/compose`, khai báo các kiểu `LoadRequest`, `Project`, `LoadError` và nhận đề bài qua `load_project`. Tích hợp CLI Rust với `compose config`, `--format json`, `--services` và `--profiles`. Ghim schema Compose đã đối chiếu với bản tham chiếu. Dùng parser YAML Rust sau khi qua fixture về YAML anchors, aliases, tags và scalar coercion.
- [ ] Implement discovery tên `compose.yaml`, `compose.yml`, `docker-compose.yaml` và `docker-compose.yml`, override mặc định, `-f`, `COMPOSE_FILE`, `--project-directory`, tên project và `--env-file`. Test ưu tiên tên project, thứ tự file và đường dẫn từ thư mục khác.
- [ ] Port nội suy theo từng file, `.env`, `$$`, mặc định, biến rỗng/thiếu, include, extends, merge theo kiểu tài nguyên, `!reset` và `!override`. Test merge mount theo target, quyền ưu tiên `command`, vòng lặp include/extends và profile có dependency tùy chọn.
- [ ] Tạo mô hình dự án typed, chuẩn hóa cú pháp ngắn/dài, đường dẫn và mặc định, kiểm tra lỗi giữ file/service/trường. So sánh cả project hợp lệ và input lỗi. `config` chấp nhận mô hình hợp lệ kể cả khi backend chưa thể thi hành một capability.

**Nghiệm thu** — `cargo test -p rdocker-compose --locked` và baseline `config` pass. Trường hợp lỗi phân biệt rõ lỗi YAML/schema với Compose hợp lệ nhưng thiếu capability ở runtime. `config` chạy được trên máy test không có Docker daemon.

## Phase 2 · Hoàn thiện năng lực của Engine Rust

**Phụ thuộc** — Hợp đồng fixture Phase 0. Có thể triển khai song song với loader. **Đầu ra** — `rdockerd` đủ năng lực cho stack nhiều service dùng image có sẵn.

- [ ] Thêm model và route mạng, quyền sở hữu, reservation port, DNS theo tên service và alias, publish TCP/UDP, nhiều network/project. Runtime chọn cơ chế Linux rootless đã qua test trên Linux/WSL. Test xung đột port, địa chỉ bind, cùng tên service ở hai project và hoàn tác reservation khi attach thất bại.
- [ ] Thêm bind mount, named/anonymous/external volume, read-only và `configs`/`secrets` nguồn file. StateStore ghi owner/reference. Test đường dẫn tương đối đã chuẩn hóa, trùng tên resource ngoài, volume qua recreate và `down -v` giữ external volume.
- [ ] Thêm healthcheck, restart policy, trạng thái container, ordered events, streaming log, `exec`/TTY và tín hiệu stop cho đường chạy native. Xác minh lại lỗi `exec` rootless hiện được ghi nhận trên WSL 2. Chạy các bài signal, EOF, exit code, dependency healthy và log reconnect bằng Youki thật.
- [ ] Ghi intent trước thao tác nhiều bước. Phục hồi bằng quan sát task/storage sau restart và giải phóng reservation khi đã xác minh tài nguyên không tồn tại. Tạo lease ở daemon theo tên project đã chuẩn hóa trong data root hiện hành. Lease đi từ quan sát đến thi hành `up`/`down` với thế hệ đơn điệu, được xác nhận lại ở mọi thao tác thay đổi state. Khi client mất kết nối hoặc lease bị bỏ, chờ tác vụ đang chạy kết thúc hoặc hủy, rồi nạp lại trạng thái trước khi cấp lease tiếp theo. Reservation tên/cổng/volume dùng chung vẫn giữ ở cấp tài nguyên. Test kill daemon, lease cũ và hai project tranh một cổng.

**Nghiệm thu** — `cargo test --workspace --locked` và `tests/compat/engine-unix.sh` pass. Cùng một fixture web + DB chạy được qua socket test, DNS thông, port truy cập được, dữ liệu volume còn sau recreate, healthcheck đổi đúng trạng thái.

## Phase 3 · Điều phối Compose và CLI native

**Phụ thuộc** — Phase 1 và 2. **Đầu ra** — CLI và Desktop điều phối các project dùng image có sẵn qua đường Rust.

- [ ] Tạo `ObservedProject`, `Operation`, `Plan`, DAG dependency, các điều kiện `service_started`, `service_healthy`, `service_completed_successfully`. So sánh container theo nhãn project/service, cấu hình và image. Test `up` không đổi, `--force-recreate`, `--no-recreate`, `--no-deps`, orphan và scale.
- [ ] Gọi qua `engine_client.rs`, lấy lease trước snapshot cho thao tác thay đổi trạng thái project, và retry bằng snapshot mới khi thế hệ đã đổi. Trả lease khi xong thao tác thay đổi, để việc theo dõi log dài tiếp tục ngoài lease. Thêm `up`, `create`, `start`, `stop`, `restart`, `down`, `ps`, `logs`, `exec`, `run`, `pull` và `events` theo fixture. Test hai `up`, `up` và `down` đồng thời, detach/attach, `--wait`, `--exit-code-from` và service lỗi giữa `up`. Quan sát thao tác đã áp dụng riêng với bước chưa thực hiện.
- [ ] Thêm lệnh native cho bề mặt `rdocker` đang có người dùng và Desktop đang gọi, gồm `version`, `info`, `ps`, `inspect`, vòng đời container, image, `pull`, `save` và các lệnh liên quan. Lập danh sách cờ/output trong Phase 0 và test mỗi caller được chuyển. CLI Windows giữ cách resolve thư mục hiện tại và exit code của subprocess.
- [ ] Dùng `EngineClient` hiện có ở Desktop và adapter CLI Rust cung cấp cùng cấu trúc output. Test lỗi dài, hủy tác vụ, chọn project khác và cập nhật inventory sau lỗi một phần.

**Nghiệm thu** — `tests/compat/compose-unix.sh` chạy được bằng CLI native. Bộ đối chiếu pass cho nhiều project dùng image sẵn trên cả CLI và Desktop. Máy test riêng có thể chạy các ca này khi Docker CLI/plugin vắng mặt.

## Phase 4 · Builder Rust và `up --build`

**Phụ thuộc** — Kho OCI và runtime Phase 2. Tích hợp vào tập lệnh Phase 3. **Đầu ra** — Build image vào cùng engine và chạy nguyên YAML/Dockerfile trong ma trận.

- [ ] Tạo crate `crates/builder` với `BuildRequest`, `BuildGraph` và `compile`. Hỗ trợ context cục bộ, `.dockerignore`, include/exclude, `ARG`, `FROM`, `RUN`, `COPY`/`ADD`, metadata, multi-stage, `COPY --from`, `target`, `platform` và `build.network`. Giữ ngữ nghĩa symlink, quyền, owner và whiteout theo kết quả tham chiếu.
- [ ] Triển khai executor cho đồ thị build, snapshot copy-on-write nơi backend hỗ trợ, tính cache theo đầu vào có ảnh hưởng thật, chia sẻ tác vụ trùng và giới hạn song song. Test sửa tệp bị ignore giữ cache, sửa input hữu hiệu làm mất cache đúng nhánh, build lạnh/ấm, cancel và temp cleanup.
- [ ] Bổ sung `RUN --mount` cho cache/bind/tmpfs/secret/ssh trong phạm vi ma trận, cùng registry auth và artifact OCI. Khóa publish theo tag và chỉ cập nhật sau khi blob/image đều hoàn tất. Test build song song cùng tag, worker lỗi, ghi đầy đĩa, secrets không lưu trong layer hoặc log.
- [ ] Tích hợp `rdocker build`, `rdocker compose build` và `up --build` cùng pull policy và thứ tự build project. Mở rộng platform, additional contexts, build cache import/export và output bằng fixture riêng. Kiểm thử kiến trúc đích và frontend bên ngoài theo capability trước khi thêm vào ma trận hỗ trợ.

**Nghiệm thu** — PHP + MySQL, multi-stage và stack có override build chạy từ file gốc. So sánh config image, file và metadata rootfs, exit code, cache hit/miss và dấu vết secret. Chỉ đối chiếu digest byte-for-byte khi fixture kiểm soát timestamp, compression và metadata.

## Phase 5 · Mở rộng ma trận tương thích

**Phụ thuộc** — Các đường native ở Phase 3 và 4. **Đầu ra** — Ghi được mức tương thích cho nhiều họ ứng dụng Linux dùng Compose 5.5.1.

- [ ] Thêm fixture cho nhiều mạng, alias/IPAM/IPv6, external network, named/anonymous volume, `network_mode: service:...`, profiles/include/extends phức tạp, `pull_policy`, `configs` và `secrets`, scale/recreate, `develop.watch` và resource limits thực thi được trên nền tảng đã chọn.
- [ ] Kiểm tra riêng remote context/include Git/OCI, build nhiều platform, `deploy` chạy local, driver/plugin bên ngoài, Swarm fields, Windows container và frontend Dockerfile bên ngoài. Đối chiếu với Compose 5.5.1 để xác định tính năng local, tính năng phụ thuộc nền tảng và tính năng cần adapter riêng. Bổ sung support theo fixture và giữ bảng capability có ví dụ lỗi cụ thể cho trường hợp chưa được hỗ trợ.
- [ ] Mỗi project mới có hai bài test · cấu hình chuẩn hóa và vòng đời thực. Chạy `up` hai lần, recreate khi đổi thực sự, scale, `down`, rollback fault và kiểm tra dữ liệu còn đúng. Tách kết quả Linux native khỏi WSL 2 rootless.

| Mức phát hành | Tập tính năng |
|---|---|
| Bắt buộc trên Linux x86_64 và WSL 2 rootless | Các fixture Phase 0, file local và include local, `.env`/override/profiles, bridge/DNS/port, bind/named/external volume, healthcheck, restart, `logs`/`exec`, `up`/recreate/scale/`down`, Dockerfile local/multi-stage, `.dockerignore` và image OCI. |
| Bắt buộc theo tính năng được công bố | Cache/secret/SSH mounts, alias/IPAM nâng cao, IPv6, `develop.watch`, remote Git/OCI, multi-platform, các biến thể `deploy` và output/cache exporter mở rộng. Mỗi tính năng có fixture riêng và được bật theo profile đã pass. |
| Capability theo nền tảng hoặc backend | Windows container, Swarm, plugin driver và frontend ngoài. Chỉ công bố theo backend đã có fixture nghiệm thu. |

**Nghiệm thu** — Chạy nguyên file gốc của các project luồng phổ biến và công bố ma trận theo tính năng, phiên bản và profile. Việc mở rộng hỗ trợ được chứng minh bằng fixture chạy qua cả Docker tham chiếu và rdocker.

## Phase 6 · Tối ưu dựa trên số đo

**Phụ thuộc** — Workload tương thích ở Phase 3–5. **Đầu ra** — Báo cáo trước/sau chỉ ra phần nào giảm độ trễ và RAM.

- [ ] Dùng baseline Phase 0 để phân tách parse, khởi động CLI/WSL, socket, query SQLite, snapshot, start runtime và solve/build. Lấy p50/p95, peak memory và PSS tổng của daemon, monitor, helper mạng và worker. Ghi riêng RAM workload và WSL VM. Lặp lại trong điều kiện cùng digest, cache, rootless/cgroup, filesystem và phiên bản đã ghim.
- [ ] Tối ưu theo profiler · dùng stream và buffer giới hạn cho layer/log, snapshot dùng lại, tránh parse lặp, giảm subprocess, gom truy vấn SQLite và giới hạn build song song. Thử socket activation hoặc worker theo nhu cầu sau khi test được `logs --follow`, build đang chạy, daemon restart và restart policy.
- [ ] Chốt ngưỡng đề xuất ở Phase 0 trước khi chạy so sánh · PSS idle giảm ít nhất 20% khi project đã dọn, daemon và helper ở trạng thái sẵn sàng ổn định. Đo socket activation riêng với độ trễ lệnh đầu sau idle. p95 `up --wait` giảm ít nhất 15% với image cache đã làm nóng, project web + DB được dọn và dùng volume test sạch trước mỗi lượt. Đo riêng `up` lần hai khi project đã chạy. Cold build, warm build và lần đầu sau idle có budget riêng, đề xuất chặn hồi quy quá 5% sau khi đo lại để loại nhiễu. Báo workload đạt và chưa đạt. Chạy lại parity sau mỗi thay đổi I/O, cache hoặc lifecycle.

**Nghiệm thu** — Hiệu năng được xác minh bằng báo cáo cùng điều kiện và có thể chạy lại. Lợi ích khi rảnh, đang chạy container và đang build được trình bày riêng. Các ngưỡng là mục tiêu kỹ thuật đề xuất.

## Phase 7 · Bộ cài, chuyển dữ liệu và phát hành

**Phụ thuộc** — Ma trận và benchmark đạt yêu cầu ở Phase 5 và 6. **Đầu ra** — Bộ cài mặc định vận hành bằng Rust và hỗ trợ chuyển từng project.

- [ ] Cập nhật các script build, setup, cấu hình và khởi động trong `packaging/windows/` cùng bộ test setup để cài `rdocker`, `rdockerd` và Youki. Đặt distro, service, socket, data root và profile native riêng khỏi bộ cài dùng Docker. Giữ định danh `rdocker-engine` cho bộ cài cũ trong đợt chuyển. Test cài sạch WSL 2, thời điểm sẵn sàng sau khi khởi động lại, đường dẫn Windows có dấu cách, bind mount tương đối và port localhost.
- [ ] Cung cấp backup/restore đã kiểm chứng cho named/external volume và database. Image chuyển qua pull hoặc import/export đã nghiệm thu. Chuyển từng project bằng bản sao thử nghiệm trên đích cô lập để kiểm tra. Khi chuyển thật, dừng ghi nguồn, tạo bản sao nhất quán cuối cùng, khôi phục và kiểm tra lại trước khi mở ghi ở đích. Chuyển cả kết nối và port theo project. Nếu đích đã nhận ghi, rollback phải đưa các thay đổi đó về nguồn bằng backup/restore hoặc đồng bộ đã kiểm thử trước khi mở ghi lại.
- [ ] Chạy bài test installer mới trong distro sạch, với PATH không có Docker CLI và tiến trình Docker/BuildKit vắng mặt. Chạy `rdocker compose up -d --build`, `ps`, `logs`, `exec`, restart WSL và `down` bằng CLI Windows, lặp lại trên Desktop. Rà process tree và package manifest, kiểm tra sự vắng mặt của fallback Go trong bản cài native.
- [ ] Kiểm tra upgrade và rollback bằng dữ liệu test. Bản cài cũ và state Docker vẫn có thể dùng để quay lại trong giai đoạn chuyển. Bản phát hành native dùng data root của mình. Quy trình dọn state cũ cần một quyết định riêng của người quản lý dữ liệu.

**Nghiệm thu** — Cài mới, nâng cấp, build và chạy project đa dạng trên Windows/WSL 2 và Linux. Người dùng dùng lệnh và file gốc. Báo cáo phát hành kèm ma trận tính năng, phiên bản, kết quả benchmark và hướng dẫn migrate/rollback.

## Các bài kiểm thử chặn phát hành

Các tên test dưới đây là công việc cần thêm trong phase tương ứng. Mỗi bài ghi lại điều kiện ban đầu, lệnh, kết quả mong đợi và phần tài nguyên cần kiểm tra sau lệnh.

| Phase | Test và vị trí | Điều kiện đạt |
|---|---|---|
| 1 | `env_precedence_and_interpolation_before_merge` trong `crates/compose/tests/load.rs` | JSON chuẩn hóa và mã thoát trùng tham chiếu cho cặp biến rỗng/thiếu và hai file override. Chạy qua `cargo test -p rdocker-compose --locked`. |
| 2 | `external_volume_survives_project_removal` và `lease_rejects_stale_mutation` trong `crates/engine-api/tests/` | Volume còn dữ liệu sau thao tác xóa project. Thao tác đến từ lease cũ trả lỗi và không đổi tài nguyên. Chạy qua `cargo test -p rdocker-engine-api --locked` và `sh tests/compat/engine-unix.sh`. |
| 3 | `up_is_idempotent` và `up_and_down_serialize_same_project` trong `tests/compat/compose-unix.sh` | `up` lần hai giữ ID. `up` và `down` của cùng project được áp dụng theo thứ tự lease, không để lại tài nguyên nửa chừng. |
| 4 | `ignored_file_change_preserves_cache` và `cancel_keeps_previous_tag` trong `crates/builder/tests/` | Sửa tệp bị ignore giữ kết quả cache. Hủy build giữ image cũ và giải phóng snapshot tạm. Chạy qua `cargo test -p rdocker-builder --locked` và bài tích hợp `--build` trên daemon thật. |
| 5–6 | Ma trận trong `tests/compat/smoke.py` và báo cáo `tests/bench/` | Công bố kết quả từng fixture, phiên bản tham chiếu, profile và độ biến động benchmark. |
| 7 | `packaging/windows/Test-Setup.ps1` và fixture backup/restore | Distro native sạch chạy `up --build`. Khôi phục cả dữ liệu đã có trước cutover và giao dịch phát sinh sau cutover khi thử rollback. |

## Tham chiếu

- Cú pháp và thứ tự xử lý cấu hình. [Compose Specification](https://compose-spec.github.io/compose-spec/spec.html) · [compose-go loader](https://github.com/compose-spec/compose-go/blob/main/loader/loader.go)
- Thứ tự chuẩn bị image, network, volume và chạy dependency. [Compose 5.5.1 create](https://github.com/docker/compose/blob/v5.5.1/pkg/compose/create.go) · [Compose 5.5.1 start](https://github.com/docker/compose/blob/v5.5.1/pkg/compose/start.go) · [Compose 5.5.1 down](https://github.com/docker/compose/blob/v5.5.1/pkg/compose/down.go)
- Chỉ thị Dockerfile, đồ thị/cache BuildKit và định dạng OCI. [Dockerfile reference](https://docs.docker.com/reference/dockerfile/) · [BuildKit solver](https://github.com/moby/buildkit/blob/master/docs/dev/solver.md) · [OCI specifications](https://opencontainers.org/about/overview/)
- Năng lực và số đo hiện có. [Kiến trúc rdocker](../../architecture.md) · [Năng lực runtime](../../usage.md#phạm-vi-hỗ-trợ) · [Kế hoạch engine ban đầu](2026-11-25-rdocker-engine.md)
