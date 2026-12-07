# Đối chiếu Orchestrator 23.4.0

Crate này xử lý yêu cầu tạo job thủ công theo `ModernJobsCount`, đọc job, dừng một hoặc nhiều job và tổng hợp theo trạng thái. Nó truy cập các bảng gốc trong SQL Server qua TDS. `UiPath.Orchestrator.dll` của bản cài mang mã nguồn `4ebc4d65b37d29fed1071e01d18ccde8bdffe53e`. Bộ điều khiển ở `UiPath.Orchestrator.Web.dll` gọi service trong `UiPath.Orchestrator.Application.dll`, quy tắc trạng thái ở `UiPath.Orchestrator.Core.dll` và thao tác lưu trữ ở `UiPath.Orchestrator.DataAccess.EntityFramework.dll`.

| Luồng | Đối chiếu trong bản cài |
| --- | --- |
| Tạo job | `JobsController.StartJobs`, `StartProcessDto.Validate`, `JobsService.GetArgs`, `JobCreationStrategyModernJobsCount`. Mỗi job có key riêng, các job cùng lần tạo dùng chung batch key. Hỗ trợ 1–10.000 job chờ cho release unattended đã có phiên bản trong modern folder. |
| Dừng job | `JobsManager.CanStopJob`, `StopStrategyExtensions`, `JobsRepository.StopJobsAsync`. Job Pending, Suspended và Resumed kết thúc ngay. Job Running chuyển sang Stopping hoặc Terminating. Kill có thể nâng Stopping lên Terminating. Lệnh đơn báo lỗi 1658/1659 khi trạng thái không hợp lệ. Lệnh nhiều ID bỏ qua job thiếu hoặc đã dừng. |
| Thống kê | `JobsRepository.GetJobsStatsAsync`, `JobsService.GetJobsStatsAsync`, `StatsController.GetJobsStats`. Có chín trạng thái theo thứ tự của DLL. Truy vấn lọc tenant, folder và `ProcessType=1`. |
| Lưu dữ liệu | Các câu lệnh ở `src/sql/` dùng `dbo.Jobs`, `dbo.JobEvents`, `dbo.Tenants`, `dbo.OrganizationUnits`, `dbo.Releases`, `dbo.ReleaseVersions` và `dbo.PackageEntryPoints`. Cập nhật trạng thái và sự kiện được commit trong cùng transaction. |

Chạy `cargo test -p orchestrator-core` từ workspace Rust để so sánh với các mẫu sinh bằng cách gọi DLL cục bộ. `tests/record-reference.ps1` tái tạo mẫu cho chín trạng thái, 72 tổ hợp dừng, 15 mức ưu tiên và tám giá trị biên của JobsCount. Mẫu chứa hash của assembly.

Bài thử SQL sử dụng database thử nghiệm tạo bằng `tests/sql_fixture.py` ở cấp workspace, có extended property xác định đây là bản sao schema. Nạp `tests/seed-23.4.sql` của crate, đặt `ORCHESTRATOR_TEST_SQL` thành chuỗi kết nối của bản sao rồi chạy `cargo test -p orchestrator-core --test sql_jobs -- --ignored`. Bài thử kiểm tra tạo và đọc batch, cách ly tenant/folder, hai lệnh dừng đồng thời, event và 18 tổ hợp trạng thái với chiến lược dừng thường.

Phạm vi đợt này là API dữ liệu trong một folder đã cấp quyền, với các trường DTO ở `src/sql/job_columns.sql`. Điều phối Robot/SignalR, thực thi package, quyền truy cập media, cấu hình release nâng cao, job có ràng buộc user/machine, lịch chạy, queue trigger, sự kiện ra hệ thống ngoài và chế độ bảo trì cần các thành phần tiếp theo. Dữ liệu nghiệm thu là dữ liệu tổng hợp trên bản sao schema 23.4.
