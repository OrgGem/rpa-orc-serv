SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @tenant int, @current int, @now datetime=GETUTCDATE();
DECLARE @ids TABLE (Id bigint PRIMARY KEY);
INSERT @ids(Id) SELECT DISTINCT v.Id FROM OPENJSON(@P3) WITH (Id bigint '$') v;
SELECT @tenant=t.Id FROM dbo.Tenants t JOIN dbo.OrganizationUnits f ON f.TenantId=t.Id
WHERE t.[Key]=@P1 AND t.IsActive=1 AND t.IsDeleted=0 AND f.Id=@P2 AND f.IsActive=1 AND f.IsDeleted=0;
IF @P5=1
BEGIN
    SELECT @current=j.State FROM dbo.Jobs j WITH (UPDLOCK,HOLDLOCK) JOIN @ids ids ON ids.Id=j.Id
    WHERE j.TenantId=@tenant AND j.OrganizationUnitId=@P2 AND j.IsDeleted=0;
    IF @current IS NULL OR (@current NOT IN (0,1,7,8) AND NOT(@current=2 AND @P4=2))
    BEGIN
        ROLLBACK TRANSACTION;
        SELECT CASE WHEN @current IS NULL THEN 1 ELSE 2 END AS status, @current AS state;
        RETURN;
    END;
END;
DECLARE @changed TABLE (JobId bigint, ReleaseId bigint, RobotId bigint, HostMachineName nvarchar(256),
                        State int, PreviousState int);
UPDATE j SET
    State=CASE WHEN j.State IN (0,7,8) THEN 6 WHEN @P4=2 THEN 3 ELSE 2 END,
    StopStrategy=@P4,
    StartTime=CASE WHEN j.State IN (0,7,8) THEN @now ELSE j.StartTime END,
    EndTime=CASE WHEN j.State IN (0,7,8) THEN @now ELSE j.EndTime END,
    LastModificationTime=@now
OUTPUT inserted.Id,inserted.ReleaseId,inserted.RobotId,inserted.HostMachineName,inserted.State,deleted.State INTO @changed
FROM dbo.Jobs j WITH (UPDLOCK) JOIN @ids ids ON ids.Id=j.Id
WHERE j.TenantId=@tenant AND j.OrganizationUnitId=@P2 AND j.IsDeleted=0
  AND (j.State IN (0,1,7,8) OR (j.State=2 AND @P4=2));
INSERT dbo.JobEvents (TenantId,OrganizationUnitId,ReleaseId,RobotId,HostMachineName,JobId,Action,State,PreviousState,CreationTime)
SELECT @tenant,@P2,ReleaseId,RobotId,HostMachineName,JobId,4,State,PreviousState,@now FROM @changed;
COMMIT TRANSACTION;
SELECT 0 AS status;
END TRY
BEGIN CATCH
    IF XACT_STATE()<>0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
