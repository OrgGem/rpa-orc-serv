SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();
DECLARE @machineKey nvarchar(36) = (
    SELECT LOWER(CONVERT(nvarchar(36), [Key]))
    FROM dbo.Machines WITH (UPDLOCK, HOLDLOCK)
    WHERE TenantId=@P1 AND Id=@P2 AND IsDeleted=0
);
IF @machineKey IS NULL
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(1 AS int) AS status;
    RETURN;
END;
UPDATE dbo.MachineOrganizationUnits
SET IsDeleted=1, DeletionTime=@now
WHERE TenantId=@P1 AND MachineId=@P2 AND IsDeleted=0;
UPDATE dbo.MachineVersions
SET IsDeleted=1, IsActive=0, DeletionTime=@now, LastModificationTime=@now
WHERE TenantId=@P1 AND MachineId=@P2 AND IsDeleted=0;
UPDATE dbo.Sessions
SET State=2, IsUnresponsive=0, LastModificationTime=@now
WHERE TenantId=@P1 AND MachineId=@P2 AND IsDeleted=0 AND State<>2;
UPDATE dbo.Machines
SET IsDeleted=1, DeletionTime=@now, LastModificationTime=@now
WHERE TenantId=@P1 AND Id=@P2 AND IsDeleted=0;

DELETE cs
FROM [identity].ClientSecrets cs
JOIN [identity].Clients c ON c.Id = cs.ClientId
WHERE c.ClientId = @machineKey;

UPDATE cd
SET IsDeleted = 1
FROM [identity].ClientDetails cd
JOIN [identity].Clients c ON c.Id = cd.ClientId
WHERE c.ClientId = @machineKey;

UPDATE [identity].Clients
SET Enabled = 0, Updated = SYSUTCDATETIME()
WHERE ClientId = @machineKey;

COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
