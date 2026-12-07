SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();
DECLARE @jobId bigint, @prevState int, @releaseId bigint, @orgUnitId bigint, @startTime datetime, @endTime datetime;

SELECT @jobId=j.Id,
       @prevState=j.State,
       @releaseId=j.ReleaseId,
       @orgUnitId=j.OrganizationUnitId,
       @startTime=j.StartTime,
       @endTime=j.EndTime
FROM dbo.Jobs j WITH (UPDLOCK, HOLDLOCK)
WHERE j.TenantId=@P1 AND j.[Key]=@P2 AND j.IsDeleted=0
  AND j.MachineId=@P6 AND j.HostMachineName=@P7;

IF @jobId IS NULL
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(1 AS int) AS status;
    RETURN;
END;

-- Final states (4=Faulted, 5=Successful, 6=Stopped) are immutable.
IF @prevState IN (4, 5, 6)
BEGIN
    COMMIT TRANSACTION;
    SELECT CAST(2 AS int) AS status;
    RETURN;
END;

-- Do not downgrade Stopping(2)/Terminating(3) back to Running(1) or Pending(0).
IF @prevState IN (2, 3) AND @P3 IN (0, 1)
BEGIN
    COMMIT TRANSACTION;
    SELECT CAST(3 AS int) AS status;
    RETURN;
END;

DECLARE @nextStart datetime = CASE
    WHEN @P3 IN (1, 4, 5, 6) THEN COALESCE(@startTime, @now)
    ELSE @startTime
END;
DECLARE @nextEnd datetime = CASE
    WHEN @P3 IN (4, 5, 6) THEN COALESCE(@endTime, @now)
    ELSE @endTime
END;
DECLARE @nextResume datetime = CASE
    WHEN @P3 = 8 THEN @now
    ELSE NULL
END;

UPDATE dbo.Jobs
SET State=@P3,
    Info=COALESCE(@P4, Info),
    OutputArguments=COALESCE(@P5, OutputArguments),
    StartTime=@nextStart,
    EndTime=@nextEnd,
    ResumeTime=COALESCE(@nextResume, ResumeTime),
    ServiceUserName=COALESCE(NULLIF(@P8, N''), ServiceUserName),
    LastModificationTime=@now
WHERE Id=@jobId;

IF @prevState <> @P3
BEGIN
    -- Action: 2=Started (Running), 3=Completed (Successful/Faulted/Stopped), 4=Stopped/Other
    DECLARE @action int = CASE
        WHEN @P3 = 1 THEN 2
        WHEN @P3 IN (4, 5) THEN 3
        WHEN @P3 = 6 THEN 4
        ELSE 5
    END;
    INSERT dbo.JobEvents (
        TenantId, OrganizationUnitId, ReleaseId, HostMachineName,
        JobId, Action, State, PreviousState, Info, CreationTime
    )
    VALUES (
        @P1, @orgUnitId, @releaseId, NULLIF(@P7, N''),
        @jobId, @action, @P3, @prevState, @P4, @now
    );
END;

COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
