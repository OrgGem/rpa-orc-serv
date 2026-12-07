SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();

-- Mark machine sessions on this host as Disconnected(2).
UPDATE dbo.Sessions
SET State=2,
    IsUnresponsive=0,
    ReportingTime=@now,
    LastModificationTime=@now
WHERE TenantId=@P1
  AND MachineId=@P2
  AND HostMachineName=@P3
  AND (@P4 = N'' OR ServiceUsername=@P4)
  AND IsDeleted=0;

-- Release unstarted Pending(0) jobs claimed by this host back to the folder pool.
UPDATE dbo.Jobs
SET MachineId=NULL,
    HostMachineName=NULL,
    ServiceUserName=NULL,
    LastModificationTime=@now
WHERE TenantId=@P1
  AND MachineId=@P2
  AND HostMachineName=@P3
  AND IsDeleted=0
  AND State=0;

-- Fault any orphaned Running/Stopping/Terminating jobs still attached to this host.
DECLARE @orphaned TABLE (
    JobId bigint,
    OrganizationUnitId bigint,
    ReleaseId bigint,
    PreviousState int,
    NextState int
);

UPDATE dbo.Jobs
SET State=CASE WHEN State IN (2, 3) THEN 6 ELSE 4 END,
    EndTime=COALESCE(EndTime, @now),
    StartTime=COALESCE(StartTime, @now),
    Info=COALESCE(Info, N'Robot service disconnected.'),
    LastModificationTime=@now
OUTPUT inserted.Id, inserted.OrganizationUnitId, inserted.ReleaseId, deleted.State, inserted.State
INTO @orphaned(JobId, OrganizationUnitId, ReleaseId, PreviousState, NextState)
WHERE TenantId=@P1
  AND MachineId=@P2
  AND HostMachineName=@P3
  AND IsDeleted=0
  AND State IN (1, 2, 3);

INSERT dbo.JobEvents (
    TenantId, OrganizationUnitId, ReleaseId, HostMachineName,
    JobId, Action, State, PreviousState, Info, CreationTime
)
SELECT @P1, OrganizationUnitId, ReleaseId, @P3,
       JobId, CASE WHEN NextState=6 THEN 4 ELSE 3 END, NextState, PreviousState,
       N'Robot service disconnected.', @now
FROM @orphaned;

COMMIT TRANSACTION;
SELECT COUNT(*) AS FaultedCount FROM @orphaned;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
