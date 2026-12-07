# Phạm vi đã đối chiếu với UiPath 23.4.0

Trong bản cài đã khảo sát, `UiPath.Orchestrator.dll` chứa `UiPath.Orchestrator.Startup.Program.Main`, `Startup.ConfigureServices`, `Configure` và `ValidateIdentityServerIntegration`. Web host đăng ký controller, xác thực, lớp nghiệp vụ và truy cập dữ liệu từ các assembly đi kèm. Bản Rust dùng `app` làm điểm vào HTTP, `orchestrator-core` cho nghiệp vụ Jobs, `orchestrator-sql` cho kết nối TDS và quyền folder. Identity và Catalog có tiến trình riêng.

Hai quyết định về phạm vi và lưu trữ cùng các điều kiện nghiệm thu được ghi trong [quyết định chuyển đổi](DECISIONS.md).

| Bằng chứng trên bản 23.4.0 | Cách đối chiếu |
| --- | --- |
| `UiPath.Orchestrator.dll` (SHA-256 `06729b8394aeaab34eafda778b997a217211d51786457de1d1d768ee579e4604`) và `UiPath.Orchestrator.Web.dll` | Đọc metadata và CIL từ bản cài Windows. Kiểm tra route, phạm vi quyền, DTO và response từ Swagger `/swagger/v16.0/swagger.json` của bản lab. |
| `UiPath.Orchestrator.Core.dll`, Application, DataAccess.EntityFramework | Gọi các phương thức tham chiếu với dữ liệu tổng hợp. Đối chiếu quy tắc trạng thái, priority và dừng job. Ghi dữ liệu thử vào bản sao cấu trúc SQL Server, kiểm tra cả trạng thái lẫn bản ghi sự kiện. |
| Identity Server và Resource Catalog | Đối chiếu discovery, lỗi OAuth, health, yêu cầu xác thực, hình dạng message và ánh xạ scope. Chạy lại bằng token thật do tiến trình Rust ký và dữ liệu tổng hợp trong schema gốc. |

## Các đường gọi Orchestrator

Tên thao tác OData dưới đây dùng namespace của Swagger 23.4. Ví dụ đường dẫn tạo job là `POST /odata/Jobs/UiPath.Server.Configuration.OData.StartJobs`. Các API theo folder nhận `X-UIPATH-OrganizationUnitId`, `X-UIPATH-FolderKey` hoặc đường dẫn folder đầy đủ, gồm cả header UTF-16LE/Base64. Quyền được tra cứu từ partition đã ký và các bảng phân quyền trong `dbo`. [Quy ước header của UiPath 23.4](https://docs.uipath.com/orchestrator/standalone/2023.4/api-guide/building-api-requests)

`GET /odata` trả danh mục các tập entity của bản Rust. `GET /odata/$metadata` trả JSON CSDL 4.0 cho các trường, kiểu và thao tác tương ứng. Bộ đối chiếu HTTP kiểm tra mô hình này với phần tương ứng của metadata trên bản cài 23.4. [Trích mô hình từ CSDL tham chiếu](tests/odata_model.py)

| Nhóm | Hành vi có thể dùng | Phạm vi đã kiểm tra |
| --- | --- | --- |
| Tình trạng dịch vụ | `GET /api/status`, `/api/Status/Get`, `/api/status/version` | Kết nối SQL và bảng lõi, HTTP 200/503. Thông tin version tương thích với build tham chiếu 23.4.0. |
| Releases | Danh sách, chi tiết theo ID và tìm theo tên để lấy `Key` | Modern folder đã có release. `Processes.View` cùng scope đọc Execution. [Đối chiếu Releases](app/src/releases/REFERENCE.md) |
| Jobs | Danh sách, chi tiết, `StartJobs`, `StopJob`, `StopJobs` và `GET /api/Stats/GetJobsStats` | Tạo batch `ModernJobsCount` cho unattended release. Dừng theo trạng thái, phân trang và thống kê. Lọc bằng trên Id, Key, State hoặc ReleaseName. Sắp xếp theo Id, CreationTime, StartTime hoặc EndTime. [Bằng chứng từ DLL](crates/orchestrator-core/REFERENCE.md) |
| Queues | Danh sách và chi tiết theo ID của `QueueDefinitions` và `QueueItems`, thêm giao dịch bằng `UiPathODataSvc.AddQueueItem` | Thêm giao dịch ở trạng thái New vào queue đã tồn tại, lưu nội dung, priority, thời gian hoãn và hạn xử lý. Với queue bật tham chiếu duy nhất, hai lệnh đồng thời cùng reference chỉ tạo một giao dịch. Quyền và dữ liệu được giới hạn theo tenant/folder. [Quy tắc từ DLL và giới hạn](app/src/queues/REFERENCE.md) |
| Assets | Danh sách, chi tiết, tạo/sửa/xóa, `GetFiltered`, `ShareToFolders` và `GetFoldersForAsset` | Asset toàn cục Text, Bool và Integer. Thay đổi tại một folder được nhìn thấy từ folder đã liên kết. Gỡ liên kết cuối cùng xóa asset. Quyền nguồn và quyền đích được kiểm tra riêng. [Quy tắc chia sẻ của UiPath](https://docs.uipath.com/orchestrator/standalone/2023.4/user-guide/managing-assets-in-orchestrator) |

## Identity và Catalog

Identity đọc các bảng `identity.Clients`, `ClientDetails`, `ClientGrantTypes`, `ClientSecrets`, `ClientScopes`, `ApiScopes`, `ApiResources` và `Partitions` cho luồng confidential client. Phía nhận kiểm tra issuer, chữ ký, thời hạn, audience và partition. Endpoint `POST /identity/connect/introspect` xác thực API gọi qua `ApiResourceSecrets` và trả các scope của API đó khi token hợp lệ. Bộ thử bao gồm thay khóa, client hết hiệu lực, audience sai và trường hợp client publisher gọi API nghiệp vụ. [Hợp đồng Identity](crates/orchestrator-identity/README.md)

Resource Catalog nhận sự kiện tại `POST /api/messagebus`. Các API đọc gồm `GET /Entities`, `/Entities/Search`, `/Entities/{entityType}` và `/Entities/{entityKey}/Dependencies`. Một asset liên kết ở hai folder có cùng entity key. Catalog ghi quan hệ vào `resx.EntityDependencies` và ghi tag của entity trong cùng transaction với sự kiện. Quyền đọc đến từ folder trong `dbo`. Bộ thử đã kiểm tra cả cấu hình `resx` và `dbo` nằm ở hai database riêng. [Hợp đồng và kiểm thử Catalog](crates/orchestrator-catalog/README.md)

## Phần còn lại của bản chuyển đổi

Swagger v16 của riêng Orchestrator liệt kê **405 thao tác trên 335 đường dẫn**. Bản Rust có xử lý cho **22 thao tác** trong số này, tính mỗi cặp phương thức và đường dẫn một lần. Con số gồm 1 thao tác trạng thái, 6 thao tác Jobs và thống kê, 2 Releases, 5 Queues và 8 Assets. Các alias trạng thái và API của hai dịch vụ còn lại được tính riêng. Mức tương thích của từng thao tác phụ thuộc các trường DTO, quyền và tùy chọn OData mô tả ở trên.

Ghi một job `Pending` và dừng job trong SQL mới bao phủ phần điều phối dữ liệu. Phân phối package tới Robot, SignalR/heartbeat, thực thi workflow, lịch và trigger, vòng đời giao dịch khi Robot nhận việc, license runtime, UI, audit đầy đủ và báo cáo vẫn cần triển khai và nghiệm thu với runtime tương ứng.

Ở Identity, luồng đăng nhập trình duyệt, authorization code/PKCE, MFA, liên kết AD/SAML và quản trị danh tính còn mở. Ở Catalog, các API quản trị và các trường hợp quyền kế thừa hoặc quyền ở cấp tenant còn cần đối chiếu. Các thao tác ghi asset có mã hóa hoặc dùng credential store phụ thuộc vào kho khóa và quy tắc bảo vệ dữ liệu của deployment. Kết quả hiện tại xác nhận các luồng trong bảng trên chạy độc lập với tiến trình .NET.

Kết quả lần chạy gần nhất và các luồng cần môi trường nghiệm thu tiếp theo nằm trong [bàn giao kỹ thuật](HANDOFF.md).
