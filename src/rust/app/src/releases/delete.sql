SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();

IF NOT EXISTS (
    SELECT 1 FROM dbo.Releases WITH (UPDLOCK, HOLDLOCK)
    WHERE TenantId=@P1 AND OrganizationUnitId=@P2 AND Id=@P3 AND IsDeleted=0
)
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(1 AS int) AS status;
    RETURN;
END;

IF EXISTS (
    SELECT 1 FROM dbo.Jobs WITH (HOLDLOCK)
    WHERE TenantId=@P1 AND ReleaseId=@P3 AND IsDeleted=0 AND State IN (0, 1, 2, 3, 7, 8)
)
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(2 AS int) AS status;
    RETURN;
END;

UPDATE dbo.ReleaseVersions
SET IsDeleted=1, DeletionTime=@now, LastModificationTime=@now
WHERE ReleaseId=@P3 AND IsDeleted=0;

UPDATE dbo.Releases
SET IsDeleted=1, DeletionTime=@now, LastModificationTime=@now
WHERE TenantId=@P1 AND OrganizationUnitId=@P2 AND Id=@P3 AND IsDeleted=0;

COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
