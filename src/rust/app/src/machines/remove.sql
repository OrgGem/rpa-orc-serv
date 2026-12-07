SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();
IF NOT EXISTS (SELECT 1 FROM dbo.OrganizationUnits WHERE TenantId=@P1 AND Id=@P2 AND IsDeleted=0 AND IsActive=1)
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(1 AS int) AS status;
    RETURN;
END;
UPDATE mou
SET IsDeleted=1, DeletionTime=@now
FROM dbo.MachineOrganizationUnits mou
JOIN OPENJSON(@P3) WITH (Id bigint '$') m ON m.Id=mou.MachineId
WHERE mou.TenantId=@P1 AND mou.OrganizationUnitId=@P2 AND mou.IsDeleted=0;
COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
