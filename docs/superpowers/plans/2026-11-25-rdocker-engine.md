# Kế hoạch triển khai rdocker

**Mục tiêu** · `rdocker` là lệnh chính và dùng cú pháp tương thích Docker. Thay Docker Engine bằng backend Rust để giảm RAM và độ trễ, đồng thời giữ nguyên Dockerfile, Compose YAML và tham số lệnh.

**Kiến trúc** · Docker CLI, Compose và Buildx kết nối đến một Unix socket qua Docker context. Engine Rust quản lý vòng đời, image, mạng và volume. Youki thực thi OCI container. BuildKit được khởi động theo yêu cầu để giữ hành vi Dockerfile và Buildx trong bản tương thích đầu tiên.

**Nền tảng** · Linux amd64 với cgroup v2 là môi trường nghiệm thu đầu tiên. Trên Windows, Engine Linux chạy trong một distro WSL 2 riêng. CLI và Compose hiện tại trong PowerShell kết nối qua Docker context trỏ vào named pipe riêng của `rdocker`. WSL 2 là mục tiêu kiểm thử riêng, vì mạng, bind mount và quản lý bộ nhớ khác Linux native.

## Tiến độ hiện tại

- [x] Đặt tên lệnh `rdocker`. `rdocker compose config` dùng Compose chính thức và đã kiểm tra merge YAML với `.env` từ PowerShell.
- [x] Chạy bộ đối chiếu `version`, `run`, Compose và Dockerfile multi-stage trên Docker Desktop. Có script nghiệm thu và đo thời gian chạy trong `tests/`.
- [x] Chạy `rdocker version` và `info` qua Unix socket Linux với Docker CLI 29.8.2. API thử nghiệm thương lượng ở 1.40. ID SQLite giữ nguyên qua restart. Tạo tên đồng thời đã có test tại tầng state.
- [x] Pull Alpine theo digest qua Engine Rust và kiểm tra image bằng CLI. Store xác minh kích thước và SHA-256 trước khi công bố blob, lưu image reference trong SQLite và dùng lại blob theo digest.
- [x] Nối materializer và OCI bundle rootless vào trình giám sát riêng và API `create/start/attach/wait`, cùng `ps`, `inspect`, `logs`, `kill`, `stop`, `rm` và `exec` không tương tác. Docker CLI đã qua test với runtime double cho `run --rm`, mã thoát, stream, detached, `exec` và khôi phục kết quả container qua restart Engine.
- [x] Đối chiếu `stop` giữa Docker Engine 29.8.2 và rdocker dùng runtime giả lập. Ba ca cùng cho mã thoát mong đợi khi dùng tín hiệu dừng đã lưu, timeout đã lưu và `docker stop --timeout` ghi đè timeout đã lưu.
- [x] Xác nhận lỗi startup của Youki 0.8.0 thật được trả về Docker CLI. `--rm` dọn container, bundle và OCI state còn sót lại sau lỗi cgroup.
- [x] Nghiệm thu `run --rm`, `stop` và container detached qua lần khởi động lại Engine với Youki 0.8.0 thật. Docker CLI 29.8.2 chạy trong Ubuntu 24.04.5 trên WSL 2 với systemd cgroup v2, `--network none` và một UID/GID map. `wait`, `logs` và `rm` vẫn hoạt động sau khi Engine khởi động lại.
- [x] Đo `run --rm` với Alpine đã cache trên Ubuntu WSL 2. Bản debug chạy từ ext4, làm nóng 10 lượt và đo 100 lượt. Kết quả p50 là 765,4 ms và p95 là 816,3 ms.
- [x] Nghiệm thu `docker restart` và `docker start` cho container giữ lại sau khi thoát, dùng Youki 0.8.0 rootless trên WSL 2. ID, filesystem và log được giữ qua các lần chạy. Ca kiểm thử kiểm tra cả `--signal` và `--timeout=0`. `wait` đang chờ nhận mã thoát của lần chạy đã đăng ký, kể cả khi container đã chạy lại.
- [x] Nghiệm thu xuất image bằng `rdocker save`. Ca kiểm thử xác nhận chọn tag, ID cấu hình và layer trong tar. Docker Engine 29.8.2 đã nạp archive và chạy image đã nạp. Chiều nhập archive vào rdocker đang chờ triển khai.
- [ ] Nghiệm thu `exec` với Youki thật. Youki 0.8.0 trả `EPERM` tại bước vào PID namespace với tài khoản rootless trên WSL 2, kể cả khi gọi Youki CLI trực tiếp. TTY, stdin, port, volume và mạng mặc định vẫn cần triển khai.
- [x] Nghiệm thu Compose 5.5.1 với `network_mode: none` trên WSL 2 và Youki rootless. Hai project chạy trên cùng daemon tạm. Test xác nhận `up -d --wait`, lọc service, `logs`, `start`, `stop`, `restart`, recreate và `down` theo project.
- [ ] Hoàn tất mạng, volume, healthcheck và event stream cho các workflow Compose rộng hơn. Buildx, bridge Windows và benchmark so sánh vẫn đang chờ.

## Hợp đồng tương thích

- Baseline ban đầu lấy từ máy hiện tại gồm Docker Engine và CLI 29.8.2, Engine API 1.56, Compose 5.5.1 và Buildx 0.37.2. Mở rộng phạm vi client sau khi có kết quả kiểm thử từng tổ hợp phiên bản.
- Lệnh chính là `rdocker run`, `rdocker build`, `rdocker compose up -d --build`, `rdocker compose logs`, `rdocker compose exec` và `rdocker compose down`. Frontend chuyển tiếp tham số đến Docker CLI chính thức để giữ hành vi CLI, Compose và Buildx. Nó chọn socket của rdocker theo mặc định hoặc đọc đích từ `RDOCKER_HOST`. Docker context `rdocker` vẫn là đường kiểm thử tương thích cho `docker --context rdocker …`.
- Compose chính thức tiếp tục đọc `compose.yaml`, `docker-compose.yml`, file override, `.env`, profiles, anchors, `include` và `extends` theo phiên bản đang dùng. Tương thích một tính năng ở cấp workflow còn yêu cầu Engine thực hiện đúng hành vi sau khi Compose đã đọc file.
- Engine quản lý nhãn của Compose, tên tài nguyên, service DNS, thứ tự khởi động dựa trên healthcheck, volume qua các lần `down` và `up`, cùng hành vi recreate. Các file `daemon.json` và tính năng dành cho Swarm, Windows containers, plugin storage/network, GPU, hoặc các tùy chọn host đặc thù được ghi riêng theo từng khả năng hỗ trợ.
- Docker Engine API cần đúng mã HTTP, trường JSON, luồng dữ liệu, thứ tự sự kiện quan trọng và vòng đời. Chỉ công bố phiên bản API sau khi chạy được bộ kiểm thử tương ứng. Trường làm thay đổi cách cô lập hoặc lưu trữ phải được thực hiện đúng hoặc trả lỗi rõ ràng.
- `rdocker` có state và socket riêng. Tài nguyên được tạo trên Docker Engine hiện tại cần chuyển qua định dạng xuất/nhập tương ứng. Chuyển context chỉ đổi đích API.

## Ranh giới triển khai

| Đường dẫn dự kiến | Trách nhiệm |
|---|---|
| `crates/rdocker/src/main.rs` | Lệnh `rdocker`, chọn backend và chuyển tiếp cú pháp đến CLI chính thức |
| `crates/rdockerd/src/main.rs` | Khởi động Engine, nhận Unix socket, quản lý thời gian chờ và dừng an toàn |
| `crates/engine-api/src/` | Định tuyến Engine API, schema theo phiên bản, error mapping, HTTP upgrade và streaming |
| `crates/engine/src/` | Dịch yêu cầu API thành thao tác image, container, network, volume và build |
| `crates/state/src/` | Metadata SQLite/WAL, đặt tên duy nhất, reservation, sự kiện và phục hồi |
| `crates/runtime/src/` | OCI bundle, cấu hình Youki, khởi chạy và truy vấn trạng thái runtime |
| `crates/monitor/src/` | Tiến trình giám sát container, tín hiệu, log, mã thoát và restart policy |
| `crates/images/src/` | Registry, content store, xác minh digest, nhập/xuất và snapshot |
| `crates/network/src/` | Bridge, cổng publish, DNS và hoàn tác khi cấp phát thất bại |
| `crates/volumes/src/` | Bind mount, named volume, tham chiếu và quy tắc dọn dẹp |
| `crates/builder/src/` | Vòng đời BuildKit, phiên Buildx, xuất kết quả vào image store |
| `crates/windows-bridge/src/` | Named pipe Windows theo tài khoản, chuyển tiếp đến socket WSL và khởi động distro theo yêu cầu |
| `tests/compat/` và `tests/bench/` | So sánh với Docker Engine thật, fixture Compose và đo hiệu năng |

**Giao diện giữa các phần** · API gọi Engine bằng cấu hình container đã chuẩn hóa. `ImageStore` resolve image và trả `SnapshotRef` cùng image config. `Runtime` nhận bundle từ Engine và trả định danh tác vụ. `Monitor` sở hữu I/O và ghi trạng thái kết thúc theo `ContainerId`. `StateStore` quản lý vòng đời, reservation và checkpoint phục hồi. `Builder` nhập image hoàn tất qua chính `ImageStore`. Tên module có thể đổi khi tạo workspace nếu trách nhiệm và hợp đồng giữa các phần vẫn được giữ.

**Quản lý vòng đời** · Engine nhận socket từ systemd khi có kết nối trên Linux có systemd. Mỗi container active có monitor nhỏ để giữ log, exit status và restart policy qua lần Engine thoát hoặc khởi động lại. Khi Engine rảnh và không còn kết nối dài hạn, build hoặc thao tác đang chạy, nó có thể thoát sau thời gian chờ. Giai đoạn đầu giữ service chạy để so sánh và kiểm tra phục hồi, rồi mới bật cơ chế thoát khi rảnh.

## Phase 0 · Đo baseline và ghi hợp đồng

**Đầu ra** · Ma trận tương thích và bộ kiểm thử đối chiếu có thể chạy lại trước khi chạm vào runtime.

- [ ] Ghim phiên bản CLI, Compose, Buildx, Docker Engine và Linux VM. Tạo các fixture bằng image được ghim digest và tên project riêng để dọn độc lập.
- [ ] Ghi request/response bằng proxy trong môi trường test riêng khi chạy `docker run`, `docker build`, `docker buildx build`, `docker buildx bake`, `docker compose up --build`, `logs`, `exec`, `restart` và `down`. Ghi endpoint, thứ tự cần thiết, transport upgrade và schema. Bỏ dữ liệu auth, secrets và biến nhạy cảm khỏi log.
- [ ] Lưu kết quả chuẩn cho `compose config`, trạng thái `inspect`, stdout/stderr, mã thoát, tên/nhãn tài nguyên và sự kiện. Chuẩn hóa trường thay đổi mỗi lần như UUID, PID, timestamp và ephemeral port.
- [ ] Tạo fixture cho Compose file nhiều lớp và `.env`, app + DB + healthcheck, build multi-stage có secret test, bài test volume qua restart, registry cục bộ và app interactive có TTY.
- [ ] Đo cùng workload trên Docker Engine Linux native. Mỗi nhóm có ít nhất 10 lượt làm nóng và 100 lượt đo. Ghi p50/p95, PSS idle, PSS theo số container hoạt động, dung lượng cache và thời gian build cold/warm. Ghi riêng số đo WSL 2 và số đo từ CLI Windows.

**Nghiệm thu** · Bộ baseline chạy lặp lại trên Docker, phân biệt lỗi hành vi với trường biến động và ghi đủ yêu cầu API, đặc biệt là đường build. Số đo hiện có từ Windows là 193 MiB PSS cho `dockerd` + `containerd` khi idle, 485 ms p50 và 533 ms p95 trên 25 lần `docker run` với Alpine cache sẵn. Dữ liệu này dùng làm mốc ban đầu cho máy hiện tại.

## Phase 1 · Socket, API và trạng thái bền vững

**Đầu ra** · Docker CLI chính thức kết nối được với backend Rust qua context riêng.

- [ ] Tạo workspace Rust, listener Unix socket, giới hạn quyền truy cập và thư mục state riêng. Với WSL, xác nhận context từ CLI Linux trong distro trước. Kiểm thử thiết kế bridge bằng `/_ping` từ PowerShell sau khi có socket Linux, rồi hoàn thiện bridge ở Phase 6.
- [ ] Làm `/_ping`, `/version`, `/info`, version prefix và negotiation. Dùng request thực tế kiểm chứng `HEAD`, JSON, header `API-Version` và thông báo lỗi khi phiên bản nằm ngoài phạm vi.
- [ ] Tách route và schema khỏi domain model để tránh lưu trực tiếp request Docker làm nguồn trạng thái. Thêm reservation cho container name, intent bền vững của thao tác nhiều bước và transaction cho metadata.
- [ ] Làm sự kiện có thứ tự theo container, danh sách resources và stream có thể hủy. Bổ sung test đồng thời tạo cùng tên. Sau khi dừng Engine giữa thao tác, reservation phải được phục hồi hoặc giải phóng tùy trạng thái đã quan sát.

**Nghiệm thu** · `docker --context rdocker version` và `info` chạy bằng CLI đã ghim. API tự thương lượng đúng phiên bản, lỗi đúng dạng, restart Engine giữ tài nguyên đã ghi và hai request cùng tên chỉ có một request thành công.

## Phase 2 · Image store và vòng đời container

**Đầu ra** · Chạy image OCI sẵn có từ Docker CLI đến Youki và đo được đường chạy nóng.

- [ ] Triển khai pull OCI và Docker schema 2, chọn manifest theo platform, xác minh digest và kích thước, lưu blob theo digest. Hỗ trợ bearer auth và Docker `X-Registry-Auth` ở API. Publish manifest/tag sau khi tất cả dữ liệu bắt buộc đã xác minh.
- [ ] Giải nén layer với whiteout và opaque directory, bảo toàn quyền, ownership và symlink hợp lệ. Dùng snapshot filesystem hỗ trợ copy-on-write khi môi trường đáp ứng. Kiểm thử đường dẫn và link trong tar để file chỉ được ghi trong rootfs đã chọn.
- [ ] Gộp command, entrypoint, env, workdir và user từ image với request. Dựng OCI bundle và áp dụng namespace, cgroup, quyền tiến trình và seccomp cho profile được kiểm thử.
- [ ] Thực hiện `create`, `start`, `inspect`, `list`, `wait`, `kill`, `stop`, `restart`, `remove` và `attach`. Đăng ký `wait` trước `start` khi client yêu cầu, giữ kết quả `wait` đủ lâu với `--rm`, và dọn dữ liệu nếu tạo task rồi khởi động thất bại.
- [ ] Thực hiện giám sát foreground/detach, `logs --follow`, multiplex stdout/stderr, TTY, resize và `exec`. Kiểm tra mã thoát, stdin, tín hiệu và timeout `stop`. Khi Engine khởi động lại, đối chiếu monitor, task và OCI state trước khi tiếp nhận thao tác mới.
- [ ] Hoàn thiện `image inspect`, `images`, `tag`, `rmi`, `push`, `save` và `load`. Garbage collection phải giữ blob và snapshot được tham chiếu bởi image hoặc container, kể cả khi có pull song song.

**Nghiệm thu** · `docker run --rm alpine sh -c 'exit 7'` trả `7`. Container chạy nền tiếp tục chạy qua lần restart Engine. CLI đọc được log, TTY hoạt động, `stop` gửi tín hiệu đúng chính sách và container `--rm` được dọn sau khi đã trả trạng thái thoát. Image lưu từ Docker nạp được vào `rdocker` và xuất ngược lại trong phạm vi đã kiểm thử.

## Phase 3 · Mạng, volume và Compose dùng image có sẵn

**Đầu ra** · Compose chạy được stack nhiều service từ image registry với YAML giữ nguyên.

- [ ] Làm mạng bridge theo project, IPAM, DNS theo tên service và alias, publish port theo địa chỉ bind/protocol. Đặt reservation cho port trước khi start và hoàn tác nếu tạo mạng hoặc container thất bại.
- [ ] Làm bind mount và named volume qua API, gồm read-only và nhãn project. Phân biệt tài nguyên do project tạo với `external` network và volume. Xác minh cache/snapshot và thao tác dọn volume không tác động đến đường dẫn host ngoài mount đã cấp.
- [ ] Làm healthcheck và trạng thái `starting`, `healthy`, `unhealthy`, chính sách restart và `exec` cho health probe. Compose chịu trách nhiệm lập thứ tự theo `depends_on` và đọc trạng thái từ Engine.
- [ ] Hoàn thiện filter và label cho container/image/network/volume. Kiểm tra scale và recreate, `compose exec`, `ps`, `logs`, `stop`, `restart`, `down`, `down -v`, và cleanup khi một service khởi động lỗi.
- [ ] Chạy fixture dùng `.env`, profile, override YAML, `depends_on` có healthcheck, tên service DNS, port, named volume, external volume, configs/secrets dạng file và file mount. Chạy bằng Compose chính thức với cùng lệnh trên hai Engine.

**Nghiệm thu** · Một stack app + DB khởi động bằng `docker compose up -d --wait`. App kết nối DB qua tên service. Chạy lại `up` không tạo bản sao ngoài ý muốn. `down` giữ named volume, `down -v` dọn volume thuộc project và giữ external volume. Kiểm thử đồng thời hai project để xác nhận chúng không xung đột tên/DNS; port trùng phải trả lỗi nhất quán.

## Phase 4 · Dockerfile, Buildx và Compose build

**Đầu ra** · `docker build` và `docker compose up --build` hoạt động ngay sau khi chọn context, với Dockerfile và YAML hiện tại.

- [ ] Ưu tiên đường mặc định mà Docker CLI/Buildx thực sự dùng. Spike xác nhận `/grpc`, `/session`, HTTP upgrade, session forwarding và image export bằng Buildx đã ghim. Xác định vai trò của `/build` từ trace, rồi bổ sung nếu cần cho chế độ client đã cam kết.
- [ ] Thêm adapter Rust khởi động BuildKit theo yêu cầu, chuyển tiếp session build context, auth và nội dung build. Ghim phiên bản BuildKit và tách cache/state. Dừng worker khi hết build active và đã ghi xong cache, theo thời gian rảnh được cấu hình.
- [ ] Thực hiện đường đưa artifact từ BuildKit về `ImageStore`. Kiểm thử trường hợp mặc định của `docker build -t`, `--load`, tag mà Compose yêu cầu và `--push`. Chọn exporter/importer sau khi spike xác nhận Buildx và BuildKit thống nhất được kết quả. Build chỉ báo thành công sau khi tag đã resolve được nếu lệnh yêu cầu load.
- [ ] Chạy fixture `Dockerfile` multi-stage, `.dockerignore`, `COPY --from`, args, cache mount, secrets, SSH mount và đầu ra OCI trong profile đã chọn. Chạy thêm `docker buildx bake` với file Bake hiện có. So sánh hành vi, cấu hình image và nội dung rootfs. So digest khi fixture đã chuẩn hóa timestamp và metadata.
- [ ] Kiểm thử build song song cùng tag, hủy build, worker lỗi giữa lúc import và registry auth riêng. Bảo vệ secret khỏi log, cache public và image kết quả. Xác nhận cache còn dùng được qua lần worker dừng/khởi động.

**Nghiệm thu** · Từ một context mới, chạy nguyên `docker build -t rdocker-fixture .`, `docker run --rm rdocker-fixture`, rồi `docker compose up -d --build --wait`. Không truyền builder đặc biệt trên từng lệnh. Kiểm tra service thực sự chạy image vừa build. BuildKit là phụ thuộc on-demand để duy trì tương thích trong bản đầu; thay builder bằng Rust là dự án riêng ở Phase 7.

## Phase 5 · Giảm RAM, giảm độ trễ và kiểm thử sự cố

**Đầu ra** · Có số đo trước/sau trên cùng cấu hình và kiểm thử phục hồi sau khi giải phóng Engine rảnh.

- [ ] Đo riêng thời gian kết nối API, resolve image, tạo snapshot, OCI start và wait/cleanup. So sánh thời gian lệnh đầu tiên sau idle với thời gian khi daemon đã nóng.
- [ ] Thêm socket activation và điều kiện thoát theo trạng thái rảnh. Kết nối `attach`, `logs --follow`, event stream và build đang hoạt động giữ service theo hợp đồng. Mỗi monitor đang chạy tiếp tục ghi trạng thái khi API Engine thoát.
- [ ] Giảm tải trên đường nóng theo profiler. Giới hạn I/O buffer và công việc giải nén song song, stream layer và log, tái sử dụng snapshot, tránh sao chép rootfs mỗi lần `run` nếu backend có copy-on-write.
- [ ] Kiểm thử kill Engine, monitor và worker build ở từng điểm có thể phục hồi, disk-full trong pull/build, lỗi mount sau khi giữ port, ghi log vượt giới hạn và dọn trong lúc còn tham chiếu. Kiểm tra restart policy, PID reuse và không tái sử dụng quyền điều khiển một tiến trình khác.
- [ ] Báo cáo PSS tổng của Engine, monitor, worker, DNS hoặc helper mạng có chạy; báo riêng workload và WSL. So cold/warm build, cold/cached pull và `run` theo nhóm. Dùng cùng image digest, cgroup, chính sách cô lập và snapshot backend tương đương.

**Mục tiêu thử nghiệm** · Khi không có container, thao tác, build hoặc stream active, tiến trình thuộc `rdocker` có thể về 0 trên Linux có socket activation. Mục tiêu ban đầu là p95 warm `run --rm` thấp hơn Moby ít nhất 30% trên cùng Linux host. Báo cáo thêm độ trễ lần đầu sau idle và PSS với 1, 10, 50 container. Đo build trong khi BuildKit đang chạy để chi phí helper được tính đầy đủ. Trên Windows, đo riêng bộ nhớ bridge và VM WSL, cùng độ trễ khi phải khởi động distro. Các con số là tiêu chí đề xuất, chưa phải kết quả đã đo.

## Phase 6 · Đóng gói, chuyển dự án và phát hành thử

**Đầu ra** · Người dùng có thể chạy thử backend mới, chuyển từng project và quay về Engine cũ bằng context.

- [ ] Đóng gói Linux amd64, đặt systemd service/socket và thư mục state riêng. Trên Windows, hoàn thiện Rust bridge qua named pipe theo tài khoản đến distro WSL. Kiểm tra cả HTTP thường, kết nối upgrade cho TTY/Buildx và kết nối dài cho log. Publish ma trận CLI/Compose/Buildx/API, Dockerfile features và khác biệt Linux/WSL. Kiểm thử cài mới, nâng cấp state và khôi phục bản sao state tương thích.
- [ ] Soạn quy trình chuyển image bằng `save`/`load` hoặc `pull`. Chuyển dữ liệu volume qua backup/restore đã xác minh. Với database, dùng backup nhất quán theo DB hoặc dừng ghi trước khi sao chép volume.
- [ ] Giữ Docker context cũ và dữ liệu gốc. Chạy kiểm thử chuyển context hai chiều. Bài test rollback với dữ liệu đã ghi ở backend mới phải có bước đồng bộ hoặc restore rõ ràng vì hai backend có state riêng.
- [ ] Chạy nguyên workflow trên ít nhất ba project đại diện gồm web + DB, project có multi-stage build và project có profiles/overrides. Với PowerShell, chọn context named pipe một lần rồi kiểm tra `C:\...` và bind path tương đối từ Compose, thư mục có dấu cách, đường dẫn WSL của bind mount, `localhost` publish và khởi động lại WSL. Nếu cần chuyển đổi Windows path, chỉ áp dụng cho trường nguồn bind mount trên request Windows, dựa trên mount đã xác nhận trong distro. Dữ liệu gửi khi build tiếp tục đi qua Buildx session.

**Nghiệm thu** · Các project trong ma trận chạy từ file gốc với Docker CLI và Compose chính thức. Có kết quả benchmark từ Phase 5, hướng dẫn chuyển dữ liệu và rollback đã chạy thử. Chỉ công bố các nền tảng, phiên bản và tính năng có bài kiểm thử đạt.

## Phase 7 · Đánh giá builder Rust và mở rộng tương thích

**Đầu ra** · Quyết định thay phần builder dựa trên độ tương thích và số đo thực tế.

- [ ] Dùng profiler từ Phase 5 để xác định phần chi phí của build context, layer IO, cache và worker. Chọn một lát cắt nhỏ như giải Dockerfile multi-stage cơ bản qua thử nghiệm độc lập.
- [ ] Dùng cùng bộ fixture để đối chiếu Dockerfile frontend, cache key, secrets/SSH, exports, multi-platform và Buildx transport. Giữ khả năng chọn BuildKit cho workflow cần tính năng ngoài ma trận của builder Rust.
- [ ] Mở rộng lần lượt các profile rootless, ARM64, phiên bản client mới và các tính năng mà project thật yêu cầu. Chỉ chuyển builder mặc định khi workflow đã cam kết đạt và benchmark cho thấy cải thiện.

## Các ca kiểm thử chặn phát hành

| Ca dễ sai | Phase sở hữu | Kết quả bắt buộc |
|---|---|---|
| Container thoát ngay với `--rm` | 2 | `wait` trả exit code chính xác, nhận đủ output, không còn resource thừa |
| Pull hoặc unpack bị dừng giữa chừng | 2, 5 | Tag cũ vẫn resolve, blob chưa xác minh không được publish, thử lại tiếp tục được |
| Hai stack cùng xin một host port | 3 | Lỗi bind rõ ràng, stack đang chạy vẫn hoạt động, port được trả khi rollback |
| Compose build dùng secret và phải nạp image | 4 | Secret không xuất hiện trong log/image, service chạy đúng tag vừa build |
| API Engine restart khi container detached còn chạy | 2, 5 | Container tiếp tục chạy, `inspect`, `logs`, `stop` xác định đúng task sau khi kết nối lại |
| Rollback sau khi ghi vào volume | 6 | Backup/restore được kiểm tra dữ liệu, context cũ hoạt động với dữ liệu đã chuyển có chủ đích |

## Nguồn đối chiếu

- [Docker Engine API](https://docs.docker.com/reference/api/engine/) · [Docker contexts](https://docs.docker.com/engine/manage-resources/contexts/)
- [Compose file reference](https://docs.docker.com/reference/compose-file/) · [Các trường service trong Compose](https://docs.docker.com/reference/compose-file/services/) · [Compose interpolation](https://docs.docker.com/compose/how-tos/environment-variables/variable-interpolation/)
- [Buildx Docker driver](https://github.com/docker/buildx/blob/master/driver/docker/driver.go) · [BuildKit](https://docs.docker.com/build/buildkit/)
- [Docker CLI và transport named pipe](https://docs.docker.com/reference/cli/docker/) · [Hệ thống file Windows và WSL](https://learn.microsoft.com/en-us/windows/wsl/filesystems)
- [OCI Runtime Specification](https://github.com/opencontainers/runtime-spec) · [OCI Image Layer](https://github.com/opencontainers/image-spec/blob/main/layer.md) · [OCI Distribution Specification](https://github.com/opencontainers/distribution-spec) · [Youki](https://github.com/youki-dev/youki)
