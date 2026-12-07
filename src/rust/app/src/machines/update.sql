SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();
IF NOT EXISTS (SELECT 1 FROM dbo.Machines WITH (UPDLOCK, HOLDLOCK) WHERE TenantId=@P1 AND Id=@P2 AND IsDeleted=0)
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(1 AS int) AS status;
    RETURN;
END;
IF EXISTS (SELECT 1 FROM dbo.Machines WITH (UPDLOCK, HOLDLOCK) WHERE TenantId=@P1 AND Name=@P3 AND Id<>@P2 AND IsDeleted=0)
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(2 AS int) AS status;
    RETURN;
END;
UPDATE dbo.Machines
SET Name=@P3,
    Description=@P4,
    NonProductionSlots=@P5,
    UnattendedSlots=@P6,
    HeadlessSlots=@P7,
    TestAutomationSlots=@P8,
    AutomationType=@P9,
    TargetFramework=@P10,
    LastModificationTime=@now
WHERE TenantId=@P1 AND Id=@P2 AND IsDeleted=0;
COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
