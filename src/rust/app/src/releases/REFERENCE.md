# Releases 23.4

`GET /odata/Releases` và `GET /odata/Releases({Id})` đọc các release còn hiệu lực trong tenant và folder hiện tại. `Id` là khóa số trong URL. `Key` là GUID dùng làm `startInfo.ReleaseKey` khi gọi StartJobs. Luồng thử tìm process theo tên, lấy GUID rồi chạy job dùng cùng GUID đó. [UiPath 23.4 – Processes requests](https://docs.uipath.com/orchestrator/standalone/2023.4/api-guide/processes-requests)

Swagger do Orchestrator 23.4.0 phục vụ mô tả `Releases_Get` và `Releases_GetById` cần `Processes.View`; OAuth chấp nhận `OR.Execution` hoặc `OR.Execution.Read`. `UiPath.Orchestrator.Application.xml` mô tả các thuộc tính của `ReleaseDto`. Metadata enum của bản cài xác nhận các giá trị số của `ProcessType`, `JobPriority`, `TargetFramework`, `RobotSize` và `RemoteControlAccess`.

`read.sql` đọc các bảng `dbo.Releases`, `dbo.ReleaseVersions`, `dbo.OrganizationUnits` và `dbo.Environments` theo schema SQL Server 23.4. Quy tắc chọn version là bản ghi release-version đang hoạt động mới nhất theo thời gian tạo, rồi theo ID. Danh sách được sắp theo ID và hỗ trợ `$top`, `$skip`, `$count`, `$select` và một điều kiện `eq` trên `Name`, `ProcessKey`, `Key` hoặc `Id`. Các giá trị tìm kiếm được truyền dưới dạng tham số SQL.

Bản port trả các trường được khai báo trong `PROPERTIES` của `releases.rs`. Các phần còn lại của `ReleaseDto` gồm đối chiếu với feed để xác định phiên bản mới nhất, tham số đầu vào, metadata package, cấu hình thực thi và `$expand`. Kiểm thử dùng bản sao schema với một release trong folder Shared và version `1.0.0`.
