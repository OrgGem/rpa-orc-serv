SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();
IF NOT EXISTS (
    SELECT 1 FROM dbo.QueueDefinitions WITH (UPDLOCK, HOLDLOCK)
    WHERE TenantId = @P1 AND OrganizationUnitId = @P2 AND Id = @P3 AND IsDeleted = 0
)
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(1 AS int) AS status;
    RETURN;
END;
UPDATE dbo.QueueOrganizationUnits
SET IsDeleted = 1, DeletionTime = @now
WHERE TenantId = @P1 AND QueueDefinitionId = @P3 AND IsDeleted = 0;
UPDATE dbo.QueueItems
SET Status = 6, IsDeleted = 1, DeletionTime = @now, LastModificationTime = @now
WHERE TenantId = @P1 AND QueueDefinitionId = @P3 AND IsDeleted = 0;
UPDATE dbo.QueueDefinitions
SET IsDeleted = 1, DeletionTime = @now, LastModificationTime = @now
WHERE TenantId = @P1 AND OrganizationUnitId = @P2 AND Id = @P3 AND IsDeleted = 0;
COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
