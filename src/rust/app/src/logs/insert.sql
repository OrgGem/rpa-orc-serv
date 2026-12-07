SET NOCOUNT ON;
DECLARE @folderId bigint = NULL;
IF @P2 IS NOT NULL
    SELECT @folderId = Id
    FROM dbo.OrganizationUnits
    WHERE TenantId = @P1 AND Id = @P2 AND IsDeleted = 0 AND IsActive = 1;
IF @folderId IS NULL AND @P7 IS NOT NULL
    SELECT @folderId = j.OrganizationUnitId
    FROM dbo.Jobs j
    WHERE j.TenantId = @P1 AND j.[Key] = @P7 AND j.IsDeleted = 0;
IF @folderId IS NULL AND @P9 IS NOT NULL
    SELECT TOP 1 @folderId = mou.OrganizationUnitId
    FROM dbo.MachineOrganizationUnits mou
    JOIN dbo.OrganizationUnits ou
      ON ou.Id = mou.OrganizationUnitId AND ou.TenantId = mou.TenantId AND ou.IsDeleted = 0 AND ou.IsActive = 1
    WHERE mou.TenantId = @P1 AND mou.MachineId = @P9 AND mou.IsDeleted = 0
    ORDER BY mou.OrganizationUnitId ASC;
IF @folderId IS NULL
    SELECT TOP 1 @folderId = Id
    FROM dbo.OrganizationUnits
    WHERE TenantId = @P1 AND IsDeleted = 0 AND IsActive = 1
    ORDER BY Id ASC;

IF @folderId IS NULL
BEGIN
    SELECT CAST(1 AS int) AS status;
    RETURN;
END;

DECLARE @ts datetime = ISNULL(CONVERT(datetime, TRY_CONVERT(datetime2, @P3)), GETUTCDATE());
INSERT dbo.Logs (
    OrganizationUnitId, TenantId, TimeStamp, Level,
    WindowsIdentity, ProcessName, JobKey, RobotName,
    MachineId, Message, RawMessage, UserKey, HostMachineName
)
VALUES (
    @folderId, @P1, @ts, @P4,
    @P5, @P6, @P7, @P8,
    @P9, @P10, @P11, @P12, @P13
);
SELECT CAST(0 AS int) AS status;
