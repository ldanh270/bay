# Báo cáo kiểm thử UX/UI và bug của rdocker Desktop

**Ngày kiểm thử** 27/11/2026 · **Nền tảng** Windows x64 · **Mã nguồn** `33879c5` và các thay đổi đang có trong workspace tại thời điểm kiểm thử.

**38 phát hiện** gồm 11 bug hoặc hành vi sai và 27 vấn đề trải nghiệm. Có 3 mục P1, 31 mục P2 và 4 mục P3.

## Kết quả sau sửa

| Mục báo cáo | Thay đổi đã kiểm tra |
| --- | --- |
| BUG-01 đến BUG-10 | Kiểm thử render và chọn hàng của Containers. Thử profile trước khi lưu, giữ nháp Run/Pull sau lỗi, hiển thị hành động đúng trạng thái container, gắn lỗi log/Compose theo ngữ cảnh, và làm mới trạng thái sau khi thao tác thất bại. Lỗi một danh sách giữ cache của danh sách đó, đồng thời các danh sách khác tiếp tục cập nhật. |
| BUG-11, UX-24, UX-25, UX-27 | Setup hoàn tất Desktop và đưa cách mở CLI khi thêm PATH thất bại. Installer có lỗi theo từng bước, mở log và giải thích dữ liệu WSL được giữ khi gỡ. CLI có `--help` cục bộ và `--wsl-status`. Smoke test bộ cài dùng engine giả lập đã qua lỗi PATH, thử lại, cài lại và gỡ. |
| UX-01 đến UX-04, UX-23, UX-26 | Có chẩn đoán, Retry, sao chép lỗi, thông tin profile đang dùng và khôi phục cấu hình Setup. Inventory có thời điểm đọc. Tác vụ dài hiện tiến độ CLI và cho refresh danh sách độc lập. Pull/Run có thể tiếp tục ở nền. Pull và Compose Start/Build có thể dừng tiến trình CLI và đối chiếu lại tài nguyên. App cảnh báo trước khi đóng phiên WSL đang quản lý container. |
| UX-05 đến UX-11 | Inspector hiện hành động ở cửa sổ nhỏ, giữ đúng mục đã chọn, giữ bộ lọc theo trang và hiển thị số kết quả. Có sao chép ID/reference, xem thông tin trạng thái engine cung cấp, tìm và sao chép log. Image untagged có ID và được kiểm tra còn untagged trước khi xóa. |
| UX-12 đến UX-15, UX-22 | Run có bộ chọn image cục bộ, đường sang Pull/Compose, kiểm tra dữ liệu nhập, Enter để gửi và bảo vệ nháp khi click bên ngoài. Xác nhận Remove hiển thị loại tài nguyên, định danh và đích engine. |
| UX-16 đến UX-21 | Compose nhận đường dẫn Windows và có nút Browse, hiển thị trạng thái và khả năng engine, giữ riêng kết quả lệnh/log/status, nhớ file theo profile và kiểm tra tên project thực trước khi xác nhận Down. Refresh/F5 kiểm tra project hiện hành. |

Đợt kiểm thử sandbox đầu tiên dùng dữ liệu giả lập cho UI và bước chuẩn bị engine trong bộ cài. Kết quả nghiệm thu với engine thật được ghi bên dưới. Dừng tiến trình CLI có thể để lại thay đổi đã áp dụng trên engine. Sau khi dừng, app đối chiếu lại danh sách tài nguyên và báo người dùng kiểm tra trạng thái trước khi thử lại.

Đợt kiểm thử sau sửa đạt 46 test Desktop, 22 test workspace và Clippy. Bài tích hợp Compose chạy riêng với Docker Engine thật trong đợt nghiệm thu bên dưới.

### Nghiệm thu với WSL và Docker thật

- **Setup và CLI.** Cài sạch Ubuntu Base đã xác minh checksum trong một distro WSL 2 riêng. Setup hoàn tất Desktop khi gặp lỗi đăng ký PATH có chủ đích, lần chạy lại phục hồi khóa PATH QA. CLI cài trong QA tự kiểm tra được distro. Desktop `--check` kết nối thành công sau khi dừng và khởi động lại distro. Docker Engine 29.10.1 báo rootless.
- **Compose.** Bài `compose_through_desktop_adapter` qua trên Docker Compose v5.8.0 và Buildx v0.39.1. Đã kiểm tra build Dockerfile, nhận đường dẫn Windows của fixture, khởi chạy, status, log, restart, stop và down. CLI Windows cũng build và chạy project thành công. Cài lại Setup giữ nguyên ID container của fixture.
- **Cửa sổ Windows native.** Bản cài mới hiển thị và chọn được cả hai dòng Containers, hiện exit code và đọc được log có timestamp từ engine thật. Nút Browse mở hộp thoại Windows và có thể hủy. Việc chọn file trong hộp thoại chưa hoàn tất khi dừng thao tác cửa sổ. Chưa chạy ma trận DPI, High Contrast, IME và Narrator.
- **Gỡ cài đặt.** Uninstaller xóa Desktop/CLI, phục hồi khóa PATH của QA, giữ đĩa WSL và chính container đã tạo. Đã xác minh bằng ID container sau khi gỡ. Sau nghiệm thu, distro riêng và khóa registry do bài test tạo đã được dọn.

Lần kiểm thử ban đầu ghi nhận ba vấn đề ảnh hưởng trực tiếp đến luồng chính. Thử kết nối sai có thể ghi đè cấu hình đang dùng được, lỗi Run/Pull làm mất nội dung đã nhập, và bản cài đang mở có thể hiển thị bảng Containers trống dù có dữ liệu. Bản dựng sau sửa đã hiển thị các dòng container trong kiểm thử headless. Cần xác nhận hiển thị trên cửa sổ native dùng gói cài mới.

## Phạm vi và cách đọc

- **Sandbox** nghĩa là đã chạy qua UI egui hiện tại bằng thao tác giả lập hoặc kiểm tra trực tiếp trạng thái do UI tạo ra. Dữ liệu, lỗi và kết quả từ engine do fixture cung cấp. Kích thước đã kiểm tra gồm 800 × 540, 1079 × 540, 1081 × 540, 1150 × 730 và 1440 × 900 điểm giao diện.
- **Bản cài** nghĩa là quan sát trực tiếp cửa sổ đã mở trước khi chuyển sang sandbox riêng. Chỉ đọc màn hình. Các thao tác từ thời điểm chuyển sandbox dùng dữ liệu QA riêng.
- **Đọc mã** nghĩa là hành vi được xác định từ mã hoặc tài liệu trong repo. Các mục này cần chạy trên engine hoặc bộ cài thật nếu kết quả phụ thuộc môi trường.
- **P1** cản trở luồng chính hoặc phục hồi sau lỗi. **P2** gây sai lệch thông tin, tăng khả năng thao tác nhầm hoặc làm một tác vụ thường dùng khó hơn. **P3** gây thêm thao tác hoặc giảm khả năng đọc và khám phá.

## Kết quả theo luồng

| Luồng | Đã kiểm tra | Kết quả và giới hạn |
| --- | --- | --- |
| Khởi động và Connection | Bản cài đang mở, build hiện tại, lỗi startup, Refresh/F5, offline có và chưa có cache, socket sai, đổi profile, lưu cấu hình, phục hồi | Bản cài có engine online. Build và kiểm thử UI pass. `--check` ở sandbox độc lập trả `Wsl/E_ACCESSDENIED`, nên đường kết nối thật trong sandbox còn bị chặn. |
| Containers | Danh sách trống/nhiều dòng, lọc và xóa lọc, chọn dòng, Start/Stop/Restart, Read logs, log rỗng/lỗi, Cancel/Remove, refresh lỗi sau thao tác | UI gửi đúng ID và cập nhật fixture. Đã tái hiện sai trạng thái nút với container paused, log cũ sau lỗi và thông báo thành công cùng dữ liệu cũ. |
| Images | Danh sách trống, lọc, image có tag/digest/dangling, Pull hợp lệ/sai/lỗi/chậm, Run từ hàng, Cancel/Remove | UI xử lý đúng nhánh cơ bản trên fixture. Đã tái hiện mất nội dung Pull sau lỗi và việc thao tác chậm vô hiệu hóa Refresh. Registry, pull và xóa trên daemon thật còn chờ kiểm tra. |
| Run container | Mở từ Containers và từ hàng image, điền image/tên/lệnh, gửi form, lỗi image thiếu, Cancel/Esc, click nền, Enter | Đã kiểm tra việc truyền tham số tới fixture và cập nhật danh sách. Đã tái hiện mất form khi lỗi hoặc click ngoài. Shell, networking và vòng đời tiến trình thật được đối chiếu qua mã adapter. |
| Compose | File kiểu Windows/đường dẫn Linux, tên sai/hợp lệ, file thiếu, Up, Build & start, Status, View logs, Stop, Restart, Cancel/Down | Cả bảy thao tác đi qua form và nhận kết quả từ fixture. Buildx, healthcheck, mạng, volume, plugin thiếu và giới hạn trên từng daemon cần chạy với engine thật. |
| UI và khả năng tiếp cận | Kích thước cửa sổ, bảng có 75 dòng, tên/tag/digest dài, cây AccessKit, click và phím | Bảng hiện tại vẽ được dòng ở chiều rộng nhỏ và lớn. Inspector ở dưới bảng trên cửa sổ hẹp. Độ phóng đại Windows, High Contrast, IME và đọc màn hình toàn luồng vẫn cần kiểm tra bằng Windows thật. |
| Setup và CLI Windows | Đọc quy trình cài/cài lại/gỡ/PATH, chạy `rdocker --version` và `--help` trong sandbox | `--version` trả 0.1.0. `--help` cần WSL và bị chặn trong sandbox. Chưa chạy Setup/uninstaller hoặc thay đổi distro/PATH của máy. |

## Bug và hành vi sai

### BUG-01 · P1 · Bảng Containers trên bản cài chỉ hiện tiêu đề

**Bản cài.** Mở trang Containers khi engine báo online và có hai container. Bộ đếm hiện `1 running / 2 total`, inspector có container được chọn, và cây truy cập có hai dòng. Vùng bảng chỉ vẽ các cột Container, Image, State. Người dùng dùng chuột mất điểm chọn dòng dù app đã có dữ liệu. Bản dựng từ workspace hiện tại đã vẽ các dòng trong vùng nhìn thấy ở 800 và 1150 điểm, kể cả fixture 75 dòng. Tiêu chí đóng lỗi là cài gói mới và xác nhận các dòng hiện, click được và cuộn được trên cửa sổ native. [Kiểm thử render hiện tại](../desktop/src/view.rs#L413)

### BUG-02 · P1 · Kết nối thất bại có thể ghi đè profile đã lưu

**Sandbox.** Đang online, vào Connection, nhập distro sai hoặc socket hợp lệ về cú pháp nhưng không truy cập được, rồi bấm **Apply and connect**. App đổi đích ngay, xóa dữ liệu phiên cũ, chuyển sang Containers và báo offline. Khi lưu phiên, profile vừa thất bại được ghi vào storage. Lần sau người dùng phải nhớ tự nhập lại đích cũ. Nên thăm dò profile nháp ngay tại Connection và chỉ đổi profile đang dùng sau khi xác nhận kết nối thành công. [Áp dụng profile](../desktop/src/view.rs#L103) · [Lưu profile](../desktop/src/view.rs#L272)

### BUG-03 · P1 · Run và Pull làm mất form sau lỗi

**Sandbox.** Nhập image, tên và lệnh rồi gửi Run với image chưa có trên máy. Dialog đóng, app về Containers và báo lỗi ở đầu trang. Mở lại Run thấy form trống. Pull gặp lỗi registry cũng mất reference đã nhập. Chi phí thử lại cao nhất với lệnh shell dài. Nên giữ bản nháp, đặt lỗi cạnh form và cho phép sửa hoặc thử lại với đúng giá trị cũ. [Xử lý form](../desktop/src/view/dialogs.rs#L92) · [Xử lý submit](../desktop/src/view.rs#L248)

### BUG-04 · P2 · Container paused và restarting nhận nút như container đã dừng

**Sandbox.** Fixture gồm container `paused`, `restarting` và `exited`. Chọn container paused thấy **Start** và **Remove** khả dụng. Mã giao diện dùng `state == "running"` để chọn hành động, nên các trạng thái khác đều đi vào cùng nhánh. Người dùng được mời thực hiện thao tác chưa phù hợp với trạng thái. Cần ánh xạ hành động theo từng trạng thái và kiểm tra với Docker Engine thật. [Điều kiện running](../desktop/src/engine.rs#L72) · [Nút lifecycle](../desktop/src/view/containers.rs#L208)

### BUG-05 · P2 · Đọc log thất bại vẫn để log cũ trông như kết quả mới

**Sandbox.** Đọc log thành công, sau đó cho cùng container trả lỗi và bấm **Read logs** lần nữa. Báo lỗi nằm ở đầu trang, phần log vẫn hiện nội dung lần trước mà không có thời điểm hay nhãn dữ liệu cũ. Người dùng có thể mang log cũ đi chẩn đoán sự cố mới. Giữ log trước kèm thời gian đọc, trạng thái thất bại và nút thử lại ngay cạnh vùng log. [Xử lý kết quả log](../desktop/src/app.rs#L144) · [Vùng log](../desktop/src/view/containers.rs#L235)

### BUG-06 · P2 · Thao tác thành công và dữ liệu cũ tạo thông báo mâu thuẫn

**Sandbox.** Cho Stop thành công, rồi làm truy vấn danh sách sau Stop thất bại. UI đồng thời hiện `Container stopped.`, `Engine offline` và container ở trạng thái cũ với nút Stop. Dòng nhắc đang dùng danh sách cũ chưa chỉ rõ tài nguyên nào vừa thay đổi. Nên hiện một kết quả nhất quán cho thao tác, kèm cảnh báo chưa xác minh lại trạng thái và nút Refresh. [Cập nhật sau thao tác](../desktop/src/app.rs#L86) · [Nhận kết quả](../desktop/src/app.rs#L155)

### BUG-07 · P2 · Lỗi cũ vẫn bám vào màn hình sau khi người dùng sửa ngữ cảnh

**Sandbox.** Trong Compose, chạy Status với file thiếu rồi đổi sang đường dẫn đúng. Lỗi file cũ còn hiện và đi theo khi mở Images. Trong Connection, thông báo socket tương đối vẫn hiện khi đã nhập đường dẫn tuyệt đối cho tới lần Apply kế tiếp. Nên gắn lỗi vào thao tác hoặc giá trị đã gây lỗi, hiển thị đúng chỗ và cập nhật khi ngữ cảnh đổi. [Hiển thị lỗi chung](../desktop/src/view.rs#L139) · [Vòng đời lỗi](../desktop/src/app.rs#L122)

### BUG-08 · P2 · Hai lỗi liên tiếp chỉ còn một thông báo trong Compose

**Đọc mã.** Khi Up thất bại và refresh inventory sau Up cũng thất bại, `Dashboard` ghi lỗi inventory rồi ghi đè bằng lỗi Compose. Sidebar báo offline nhưng người dùng mất thông tin vì sao danh sách cũng không cập nhật. Nên hiển thị lỗi thao tác và trạng thái inventory trong hai vị trí tương ứng. [Xử lý kết quả Compose](../desktop/src/app.rs#L162)

### BUG-09 · P2 · Hỏng một phần inventory làm cả engine bị coi là offline

**Đọc mã.** Nếu lấy được version và Containers nhưng danh sách Images lỗi parse, lỗi timeout hoặc vượt 8 MiB, toàn bộ snapshot thất bại và mọi thao tác phụ thuộc trạng thái online bị khóa. Người dùng mất cả phần tài nguyên vẫn truy cập được. Nên tách trạng thái kết nối và trạng thái tải của từng danh sách, đồng thời nói rõ danh sách nào lỗi. [Đọc snapshot](../desktop/src/cli.rs#L145) · [Giới hạn payload](../desktop/src/cli.rs#L86) · [Đánh dấu online](../desktop/src/app.rs#L179)

### BUG-10 · P2 · Timeout để lại trạng thái thay đổi chưa rõ

**Đọc mã.** Adapter dừng tiến trình CLI khi quá hạn. Với Run, Pull hoặc lifecycle, khi adapter trả lỗi thì dashboard bỏ qua bước refresh tự động. Trạng thái cuối ở engine còn phụ thuộc lệnh đã tiến tới đâu. Người dùng có thể thử lại trước khi biết thao tác trước đã làm gì. Nên đánh dấu kết quả chưa xác định, đối chiếu inventory, rồi gợi ý thử lại khi có trạng thái mới. [Timeout subprocess](../desktop/src/process.rs#L39) · [Refresh sau mutation](../desktop/src/app.rs#L86)

### BUG-11 · P2 · Setup có thể dừng sau khi đã chép app

**Đọc mã.** Nếu đăng ký PATH thất bại, installer abort sau khi đã chuẩn bị engine, chép app và ghi uninstaller, trước khi tạo shortcut và mục Installed apps. Người dùng nhận thông báo cài thất bại nhưng có thể đã có file và distro, thiếu đường mở app thông thường. Nên có nhánh phục hồi cho lỗi PATH và hướng dẫn mở app hoặc chạy lại bước đăng ký. Cần test lỗi ghi PATH trên Windows QA. [Thứ tự tác vụ installer](../packaging/windows/rdocker.nsi#L77)

## Vấn đề trải nghiệm

### Connection và trạng thái hệ thống

**UX-01 · P2 · Màn hình offline thiếu hướng xử lý theo nguyên nhân.** Với lỗi WSL, socket, quyền truy cập hoặc thiếu chương trình, luồng hiện tại chủ yếu đưa thông báo CLI và **Open connection settings**. Người dùng mới phải tự biết nên kiểm tra distro, khởi động engine, sửa đường dẫn hay cài Compose. Nên đặt bước khắc phục và nút Retry phù hợp cạnh lỗi, với phần chi tiết CLI có thể sao chép. **Sandbox và đọc mã.** [Màn hình offline](../desktop/src/view.rs#L197) · [Báo lỗi tiến trình](../desktop/src/process.rs#L45)

**UX-02 · P2 · Khó xác định đang thao tác trên engine nào.** Sidebar hiển thị distro và version. Cùng distro có thể có nhiều user/socket, trong khi form chỉ có giá trị đang chỉnh và một nút Apply. Người dùng đổi Docker Engine/rdockerd hoặc hai socket cùng distro khó nhận ra đích đang hoạt động. Nên ghi rõ profile, user và socket đang dùng trong Connection và trong xác nhận thao tác phá hủy. Thêm đường khôi phục cấu hình cài sẵn sau khi sửa sai. **Đọc mã.** [Nhãn kết nối](../desktop/src/view.rs#L116) · [Form Connection](../desktop/src/view/connection.rs#L8)

**UX-03 · P2 · Một tác vụ chậm khóa cả các tác vụ ở trang khác.** Trong lúc Pull chậm, Refresh và thao tác tài nguyên bị khóa, kể cả sau khi đổi trang. Pull và nhiều thao tác Compose có timeout 600 giây. Spinner thiếu bước tiến độ, đích cụ thể và khả năng hủy tác vụ an toàn. Nên hiển thị tác vụ đang chạy và cho xem lại dữ liệu hoặc refresh độc lập ở nơi không xung đột. **Sandbox và đọc mã.** [Khóa job](../desktop/src/app.rs#L122) · [Thông báo đang xử lý](../desktop/src/view/chrome.rs#L122) · [Timeout](../desktop/src/cli.rs#L11)

**UX-04 · P3 · Danh sách có thể cũ dù thanh bên báo Engine online.** App đọc inventory lúc mở, khi người dùng Refresh hoặc sau một số thao tác. Thay đổi từ CLI hoặc container tự thoát có thể chưa hiện, và UI thiếu thời điểm cập nhật gần nhất. Hiển thị thời gian đồng bộ và cách làm mới ngay cạnh danh sách. **Đọc mã.** [Refresh và F5](../desktop/src/view.rs#L207) · [Cache inventory](../desktop/src/app.rs#L179)

### Containers, Images và Run

**UX-05 · P2 · Ở cửa sổ hẹp, thao tác trên container đã chọn nằm dưới vùng nhìn thấy.** Với bốn dòng, ở 800 × 540 và 1079 × 540, inspector bắt đầu gần y = 400, **Read logs** ở ngoài viewport ban đầu. Ở 1081 × 540, inspector chuyển sang phải và nút xuất hiện ngay. Người dùng click dòng dễ bỏ qua phần kết quả nằm phía dưới. Nên giữ một cụm hành động cạnh hàng đã chọn, hoặc cuộn tới inspector khi chọn trong chế độ xếp dọc. **Sandbox.** [Bố cục inspector](../desktop/src/view/containers.rs#L55)

**UX-06 · P2 · Khi container đang chọn biến mất, inspector tự chuyển sang container đầu tiên.** Sau khi container bị xóa hoặc mất khỏi lần refresh, app tự chọn mục đầu trong danh sách. Tại cùng vị trí, các nút Stop/Restart/Remove có thể áp vào container khác. Nên đưa inspector về trạng thái chưa chọn hoặc thông báo rõ đích vừa đổi. **Đọc mã.** [Khôi phục selection](../desktop/src/view/containers.rs#L31)

**UX-07 · P2 · Tìm kiếm dễ mất ngữ cảnh và khó đọc số kết quả.** Gõ filter thấy một dòng nhưng bộ đếm vẫn là tổng inventory. Chuyển Images rồi quay lại Containers làm mất filter. Trong Containers, khi filter ẩn mục đã chọn, inspector yêu cầu chọn lại ngay cả khi chỉ còn một kết quả. Nên giữ truy vấn theo trang, hiển thị số kết quả trên tổng và đưa focus đến danh sách kết quả. **Sandbox và bài test sẵn có.** [Điều hướng](../desktop/src/view.rs#L96) · [Tìm kiếm Containers](../desktop/src/view/containers.rs#L25) · [Test chọn và lọc](../desktop/src/view.rs#L506)

**UX-08 · P2 · Khó phân biệt các tài nguyên có tên dài giống nhau.** Tên container, image và digest dài bị cắt. Tooltip khi rê chuột có giá trị đầy đủ, nhưng trường định danh thiếu nút copy hoặc mở chi tiết bằng bàn phím. Cột image giữa các dòng có cùng prefix dễ bị đọc nhầm. Nên cho copy tên/ID/reference từ bảng hoặc inspector, kèm tooltip và trường có thể chọn bằng bàn phím. **Đọc mã và fixture tên dài.** [Cách cắt dòng](../desktop/src/view/theme.rs#L68) · [ID trong inspector](../desktop/src/view/containers.rs#L195)

**UX-09 · P2 · Containers thiếu dữ liệu để phân biệt đang chạy, khỏe và vừa lỗi.** Bảng chỉ có name, image, state. Inspector thêm ID rút gọn nhưng thiếu exit code, health, uptime, port và lý do dừng. Một service hiện running có thể vẫn chưa sẵn sàng. Người dùng cần CLI để xác minh các chi tiết đó. Nên ưu tiên trạng thái health, exit code và thông tin gần nhất trong inspector. **Đọc mã.** [Dữ liệu adapter nhận](../desktop/src/cli.rs#L103) · [Inspector](../desktop/src/view/containers.rs#L178)

**UX-10 · P2 · Log thiếu chỉ dẫn và công cụ dò lỗi thường dùng.** Trước lần đọc đầu tiên, vùng Logs chỉ có nút. Với log dài, adapter lấy đuôi tối đa 128 KiB trên mỗi stream, UI thiếu tìm kiếm, tải/copy toàn bộ, thời điểm snapshot và theo dõi trực tiếp. Dòng dài dùng cuộn ngang. Nên làm rõ phạm vi log, cho tìm/đổi wrap/copy, và chỉ cách follow khi cần. **Sandbox và đọc mã.** [Hiển thị log](../desktop/src/view/containers.rs#L235) · [Thu thập và đánh dấu log bị cắt](../desktop/src/cli.rs#L208)

**UX-11 · P2 · Image dangling là dòng `<none>` khó nhận diện và xử lý.** Fixture có image không tag. Hàng hiển thị `<none>`, kích thước và không có Run/Remove. Model không giữ image ID; tìm kiếm cũng thiếu ID. Nên hiện ID và nhãn “untagged”, nêu lý do thao tác bị giới hạn hoặc hỗ trợ thao tác theo ID khi engine cho phép. **Sandbox và đọc mã.** [Tham chiếu image](../desktop/src/engine.rs#L79) · [Bảng Images](../desktop/src/view/images.rs#L19)

**UX-12 · P2 · Run từ Containers buộc người dùng nhớ reference đã có trên máy.** Dialog nhận ô text cho Local image và một placeholder ví dụ. Với `--pull=never`, gõ sai tag hoặc chưa pull dẫn đến lỗi sau submit. Nút Run từ một hàng Images đã điền đúng reference. Nên dùng danh sách image local có tìm kiếm trong Run và cho đi tới Pull khi chưa có image. **Sandbox và đọc mã.** [Form Run](../desktop/src/view/dialogs.rs#L54) · [Tham số Run](../desktop/src/cli.rs#L187)

**UX-13 · P2 · Giới hạn của Run chỉ xuất hiện muộn trong dialog.** Run tạo container detached với `--network=none`. Người cần chạy web app, kết nối database hoặc publish port phải chuyển sang Compose. Nếu nhập shell command, adapter thay entrypoint bằng `/bin/sh`; image thiếu shell có thể thất bại. Nên đặt chỉ dẫn chọn luồng ngay nơi mở Run và giải thích command ảnh hưởng tới entrypoint. **Đọc mã.** [Nội dung dialog](../desktop/src/view/dialogs.rs#L59) · [Cách chạy image](../desktop/src/cli.rs#L187)

**UX-14 · P3 · Lỗi cú pháp Pull/Run thiếu thông báo cạnh ô nhập.** Nhập một reference có khoảng trắng giữa chuỗi. Nút bị vô hiệu hóa mà UI không nói lý do. Các chuỗi sai định dạng khác và tên container sai chỉ được phản hồi sau submit. Nên phân biệt trường bắt buộc, lỗi cú pháp và lỗi trả về từ registry/engine ngay cạnh input. **Sandbox và đọc mã.** [Validation form](../desktop/src/view/dialogs.rs#L50) · [Validation reference](../desktop/src/view/dialogs.rs#L114)

**UX-15 · P2 · Xác nhận Remove dùng tên chung và thiếu tác động.** Cả container và image dùng `Remove resource?` và một giá trị. Người dùng thiếu loại tài nguyên, ID/đích engine và thông tin mình đang xóa container hay gỡ tag. Với container đang chạy, Remove bị khóa mà không hướng dẫn dừng trước. Nên dùng tiêu đề theo loại, tên/ID có thể phân biệt và mô tả tác động trong một dòng. **Sandbox và đọc mã.** [Dialog Remove](../desktop/src/view/dialogs.rs#L45) · [Điều kiện Remove container](../desktop/src/view/containers.rs#L221)

### Compose

**UX-16 · P2 · Chọn file trên Windows là một điểm nghẽn ở lần chạy đầu.** Dán `C:\project\compose.yaml` bị từ chối. Form yêu cầu đường dẫn Linux nhưng chỉ có placeholder chung và dòng nhắc chọn WSL, thiếu ví dụ chuyển đổi ngay ở nơi báo lỗi hoặc nút Browse. Nên chỉ cách chuyển `C:\…` sang `/mnt/c/…` và hỗ trợ chọn file trên đích tương thích. **Sandbox.** [Input Compose](../desktop/src/view/compose.rs#L25) · [Validation đường dẫn](../desktop/src/compose.rs#L15)

**UX-17 · P2 · Nhóm hành động Compose thiếu bối cảnh trạng thái project.** Sau khi nhập đường dẫn hợp lệ về cú pháp, cả Up, Status, Restart, Stop và Down có thể được bấm dù app chưa xác minh file, plugin, hay project có đang chạy. `Up` và `Down` cũng cần kiến thức Compose để hiểu. Nên có bước kiểm tra file/project, trạng thái service và nhãn thao tác diễn giải rõ, nhất là khi engine có giới hạn build, mạng hoặc healthcheck. **Sandbox và đọc mã.** [Điều kiện bật nút](../desktop/src/view/compose.rs#L44) · [Giới hạn từng engine](usage.md#phạm-vi-hỗ-trợ)

**UX-18 · P2 · Refresh ở Compose không cập nhật trạng thái project.** Header Refresh và F5 gọi lại inventory chung. Để biết service đang chạy hay dừng, người dùng phải bấm nút Status riêng. Nên ghi rõ phạm vi của Refresh hoặc làm cho Refresh ở trang này cập nhật project đang xem. **Đọc mã.** [Refresh chung](../desktop/src/view.rs#L126) · [Truy vấn Status](../desktop/src/cli.rs#L241)

**UX-19 · P2 · Kết quả Compose chỉ có một vùng text dùng chung.** Sau Status rồi View logs, thông tin Status bị thay thế. Khi bắt đầu lần chạy mới, output trước bị xóa. Với lỗi, người dùng nhận một đoạn thông báo ở đầu trang; stderr dài có thể bị cắt còn 1.200 ký tự. Nên giữ trạng thái và log riêng, gắn tên lệnh, project, thời gian và bản chi tiết có thể sao chép. **Sandbox và đọc mã.** [Vùng output](../desktop/src/view/compose.rs#L68) · [Thay thế kết quả](../desktop/src/app.rs#L106) · [Giới hạn lỗi](../desktop/src/process.rs#L55)

**UX-20 · P2 · Đường dẫn Compose cũ có thể đi theo sang engine khác.** App giữ file và project name khi đổi trang và khi áp dụng connection mới, nhưng khởi động lại thì mất. Cùng đường dẫn trên distro khác có thể trỏ tới project khác. Nên gắn file gần đây với profile, hiển thị đích đang áp dụng, và yêu cầu xác minh lại khi đổi engine. **Đọc mã.** [Trạng thái Compose trong phiên](../desktop/src/view.rs#L45) · [Đổi kết nối](../desktop/src/view.rs#L103)

**UX-21 · P2 · Xác nhận Down thiếu tên project thực khi để tên tự động.** Dialog hiển thị đường dẫn và có tên nếu người dùng nhập. Nếu dùng tên tự suy ra, người dùng thấy đường dẫn và mô tả xóa container/mạng, thiếu tên thực và socket đang thao tác. Nên hiển thị tên project đã resolve và số service hoặc container sẽ bị ảnh hưởng. **Sandbox và đọc mã.** [Dialog Down](../desktop/src/view/compose.rs#L93)

### Khả năng tiếp cận, cài đặt và gỡ

**UX-22 · P2 · Dialog dễ mất bản nháp khi click ngoài.** Nhập Local image và tên, click nền ngoài Run dialog. Dialog đóng và lần mở sau mất bản nháp. Enter từ ô nhập cũng chưa gửi form, mặc dù người dùng vẫn có thể dùng Tab đến nút. Nên giữ nháp hoặc hỏi khi đóng form đã nhập, đồng thời hỗ trợ Enter ở ô nhập hợp lệ và focus ban đầu rõ ràng. **Sandbox.** [Cách đóng dialog](../desktop/src/view/dialogs.rs#L92)

**UX-23 · P3 · Nhãn “optional” và thông tin cho người dùng mới thiếu nhất quán.** WSL distribution và WSL user để trống được nhưng nhãn không nói optional, trong khi socket và Docker CLI có. Đường dẫn executable Linux và socket cần hiểu WSL từ trước. Nên bổ sung trạng thái đang dùng mặc định nào và ví dụ từ profile của bản cài. **Đọc mã.** [Nhãn và placeholder Connection](../desktop/src/view/connection.rs#L12)

**UX-24 · P2 · Tiến trình cài và thông tin phục hồi phụ thuộc log kỹ thuật.** Bước chuẩn bị WSL có thể chờ tải Ubuntu Base và gói Docker. Installer có dòng thông báo và log chi tiết, nhưng lỗi chung chủ yếu đưa mã và đường dẫn `setup.log`. Nếu lỗi quyền, tải, checksum hay xung đột tên distro, người mới phải tự mở log để biết bước nào hỏng. Nên tách trạng thái theo bước, có giải thích và nút mở log ngay trên màn hình lỗi. **Đọc mã.** [Tiến trình setup](../packaging/windows/rdocker.nsi#L64) · [Các bước cài engine](../packaging/windows/Install-Engine.ps1#L63)

**UX-25 · P2 · Gỡ ứng dụng giữ lại distro và dữ liệu nhưng wizard thiếu phần giải thích riêng.** Uninstaller giữ image, container và volume để cài lại. Người dùng muốn lấy lại dung lượng có thể tưởng mọi thứ đã được xóa. Nên hiện rõ dữ liệu giữ lại, đường dẫn lưu, và liên kết hướng dẫn sao lưu/dọn dữ liệu. **Đọc mã và tài liệu.** [Xác nhận và gỡ](../packaging/windows/rdocker.nsi#L39) · [Chính sách giữ dữ liệu](installation.md#cài-lại-và-gỡ-ứng-dụng)

**UX-26 · P2 · Vai trò giữ engine chạy của app thiếu dấu hiệu trước khi đóng.** Hướng dẫn Windows yêu cầu giữ desktop mở khi cần chạy container nền. Phiên giữ distro được mở khi có profile do Setup tạo. Người chạy web/database có thể đóng cửa sổ và chỉ nhận ra dịch vụ bị gián đoạn sau đó. Nên giải thích vòng đời engine trong Connection và trước khi thoát nếu đang có container chạy. **Đọc mã và tài liệu.** [Phiên WSL](../desktop/src/main.rs#L41) · [Vòng đời engine](installation.md#cài-bằng-setupexe)

**UX-27 · P3 · CLI Windows thiếu trợ giúp cục bộ khi WSL chưa sẵn sàng.** `rdocker --version` hoạt động trong sandbox. `rdocker --help` chuyển vào WSL và trả lỗi môi trường thô. Người dùng cài CLI chưa thành công khó tự tìm cách khởi động engine. Nên hiển thị trợ giúp cài đặt và chẩn đoán WSL ngay từ wrapper Windows. **Sandbox và đọc mã.** [Điểm vào CLI](../crates/rdocker/src/main.rs)

## Kiểm thử kỹ thuật

- `cargo build --manifest-path desktop/Cargo.toml --locked --offline` thành công.
- `cargo test --manifest-path desktop/Cargo.toml --locked --offline` có **13 pass**, **1 ignored**. Bài tích hợp Compose yêu cầu project và Docker socket dùng riêng.
- `cargo test --workspace --locked --offline` có **21 pass** trên Windows. Các nhóm test Linux-only không chạy trường hợp nào trên Windows.
- Bộ kiểm thử tương tác bổ sung có **7 pass**. Bộ này chạy trên bản sao mã Desktop trong sandbox, chèn `EngineClient` giả lập. Các assertion tái hiện bug kiểm tra hành vi hiện có, nên một test pass có thể xác nhận bug đang xảy ra. Mã kịch bản và kết quả chạy nằm trong thư mục QA cục bộ `target/ux-qa`.

## Nghiệm thu lại

1. Cài bản mới trong môi trường Windows QA. Kiểm tra dữ liệu hiện ở cả Containers và Images, thao tác được ở cửa sổ nhỏ và lớn, và khớp đúng phiên bản trong installer.
2. Khi một profile đang kết nối được, thử profile sai và khởi động lại app. Profile cũ vẫn hoạt động và form giữ đủ thông tin để sửa.
3. Buộc Pull, Run, Read logs và Compose lỗi ở các thời điểm khác nhau. Draft và log có trạng thái rõ ràng, loại trừ thao tác nhầm trên dữ liệu cũ.
4. Chạy Compose E2E trên Docker Engine QA với build, healthcheck, log, Stop, Restart và Down. Kiểm tra riêng project image-only có `network_mode: none` trên rdockerd và trường hợp plugin/engine không hỗ trợ.
5. Chạy nghiệm thu cài mới, nâng cấp, lỗi PATH và gỡ; thử 125%/150% DPI, High Contrast, bàn phím và Narrator trên cửa sổ native.
