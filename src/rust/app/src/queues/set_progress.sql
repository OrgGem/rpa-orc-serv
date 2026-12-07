SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @curStatus int = NULL;
SELECT @curStatus = qi.Status
FROM dbo.QueueItems qi WITH (UPDLOCK, HOLDLOCK)
JOIN dbo.QueueOrganizationUnits l
  ON l.QueueDefinitionId = qi.QueueDefinitionId AND l.TenantId = qi.TenantId AND l.IsDeleted = 0
WHERE qi.TenantId = @P1 AND l.OrganizationUnitId = @P2 AND qi.Id = @P3 AND qi.IsDeleted = 0;

IF @curStatus IS NULL
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(1 AS int) AS status;
    RETURN;
END;
IF @curStatus <> 1
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(2 AS int) AS status;
    RETURN;
END;

UPDATE dbo.QueueItems
SET Progress = @P4, LastModificationTime = GETUTCDATE()
WHERE TenantId = @P1 AND Id = @P3;

COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
