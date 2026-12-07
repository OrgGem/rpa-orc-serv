SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();
DECLARE @sessionId bigint;

SELECT TOP (1) @sessionId = s.Id
FROM dbo.Sessions s WITH (UPDLOCK, HOLDLOCK)
WHERE s.TenantId=@P1
  AND s.MachineId=@P2
  AND s.HostMachineName=@P3
  AND s.ServiceUsername=@P4
  AND s.RobotId IS NULL
  AND s.IsDeleted=0
ORDER BY s.Id DESC;

IF @sessionId IS NOT NULL
BEGIN
    UPDATE dbo.Sessions
    SET State=@P5,
        IsUnresponsive=0,
        ReportingTime=@now,
        Version=COALESCE(NULLIF(@P6, N''), Version),
        Platform=CASE WHEN @P7 <> 0 THEN @P7 ELSE Platform END,
        InstallationId=COALESCE(@P8, InstallationId),
        MachineVersionId=COALESCE(@P9, MachineVersionId),
        Enabled=1,
        LastModificationTime=@now
    WHERE Id=@sessionId;
END
ELSE
BEGIN
    INSERT dbo.Sessions (
        TenantId, OrganizationUnitId, State, IsUnresponsive,
        RobotId, JobId, HostMachineName, MachineId,
        ReportingTime, LicenseErrorCode, IsDeleted, CreationTime, LastModificationTime,
        ServiceUsername, Version, Enabled, RobotSessionType,
        MachineVersionId, InstallationId, Platform
    )
    VALUES (
        @P1, NULL, @P5, 0,
        NULL, NULL, @P3, @P2,
        @now, NULL, 0, @now, @now,
        @P4, NULLIF(@P6, N''), 1, 0,
        @P9, @P8, @P7
    );
    SET @sessionId = CONVERT(bigint, SCOPE_IDENTITY());
END;
COMMIT TRANSACTION;
SELECT @sessionId AS SessionId;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
