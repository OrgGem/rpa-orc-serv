SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();
DECLARE @curStatus int = NULL, @qDefId bigint = NULL, @acceptRetry bit = 0, @maxRetries int = 0;
DECLARE @retryNum int = 0, @ancestorId bigint = NULL, @startProc datetime = NULL, @prevSecs int = 0;
DECLARE @origFolder bigint = NULL, @prio int = 1, @ref nvarchar(256) = NULL, @specData nvarchar(max) = NULL;
DECLARE @deferOld datetime = NULL, @dueOld datetime = NULL, @hasDueOld bit = 0, @riskOld datetime = NULL;
DECLARE @enc bit = 0, @robotId bigint = NULL, @creatorId bigint = NULL;

SELECT
    @curStatus = qi.Status,
    @qDefId = qi.QueueDefinitionId,
    @acceptRetry = d.AcceptAutomaticallyRetry,
    @maxRetries = d.MaxNumberOfRetries,
    @retryNum = qi.RetryNumber,
    @ancestorId = qi.AncestorId,
    @startProc = qi.StartProcessing,
    @prevSecs = qi.SecondsInPreviousAttempts,
    @origFolder = qi.OrganizationUnitId,
    @prio = qi.Priority,
    @ref = qi.Reference,
    @specData = qi.SpecificData,
    @deferOld = qi.DeferDate,
    @dueOld = qi.DueDate,
    @hasDueOld = qi.HasDueDate,
    @riskOld = qi.RiskSlaDate,
    @enc = qi.Encrypted,
    @robotId = qi.RobotId,
    @creatorId = qi.CreatorUserId
FROM dbo.QueueItems qi WITH (UPDLOCK, HOLDLOCK)
JOIN dbo.QueueDefinitions d ON d.Id = qi.QueueDefinitionId AND d.TenantId = qi.TenantId AND d.IsDeleted = 0
JOIN dbo.QueueOrganizationUnits l ON l.QueueDefinitionId = d.Id AND l.TenantId = qi.TenantId AND l.IsDeleted = 0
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

DECLARE @elapsed int = CASE
    WHEN @startProc IS NULL OR DATEDIFF(second, @startProc, @now) < 0 THEN 0
    ELSE DATEDIFF(second, @startProc, @now)
END;

IF @P4 = 1
BEGIN
    UPDATE dbo.QueueItems
    SET Status = 3,
        EndProcessing = @now,
        Output = @P9,
        AnalyticsData = @P10,
        Progress = COALESCE(@P11, Progress),
        LastModificationTime = @now
    WHERE TenantId = @P1 AND Id = @P3;

    INSERT dbo.QueueItemEvents (
        TenantId, OrganizationUnitId, QueueDefinitionId, QueueItemId,
        TimeStamp, Action, Status, ReviewStatus, CreationTime, IsDeleted
    )
    VALUES (@P1, @P2, @qDefId, @P3, @now, 2, 3, 0, @now, 0);
END
ELSE IF ISNULL(@P5, 0) = 0 AND @acceptRetry = 1 AND @retryNum < @maxRetries
BEGIN
    UPDATE dbo.QueueItems
    SET Status = 5,
        ReviewStatus = 3,
        EndProcessing = @now,
        ProcessingExceptionType = 0,
        ProcessingExceptionReason = @P6,
        ProcessingExceptionDetails = @P7,
        ProcessingExceptionAssociatedImageFilePath = @P8,
        ProcessingExceptionCreationTime = @now,
        Output = @P9,
        AnalyticsData = @P10,
        Progress = COALESCE(@P11, Progress),
        LastModificationTime = @now
    WHERE TenantId = @P1 AND Id = @P3;

    INSERT dbo.QueueItemEvents (
        TenantId, OrganizationUnitId, QueueDefinitionId, QueueItemId,
        TimeStamp, Action, Status, ReviewStatus, CreationTime, IsDeleted
    )
    VALUES (@P1, @P2, @qDefId, @P3, @now, 2, 5, 3, @now, 0);

    DECLARE @newDefer datetime = COALESCE(CONVERT(datetime2(7), @P12, 126), @deferOld);
    DECLARE @newDue datetime = COALESCE(CONVERT(datetime2(7), @P13, 126), @dueOld);
    DECLARE @newHasDue bit = CASE WHEN @newDue IS NULL THEN 0 ELSE 1 END;

    INSERT dbo.QueueItems (
        TenantId, OrganizationUnitId, QueueDefinitionId, [Key], Priority,
        Reference, SpecificData, DeferDate, DueDate, HasDueDate,
        RiskSlaDate, Status, ReviewStatus,
        SecondsInPreviousAttempts, AncestorId, RetryNumber,
        Encrypted, IsDeleted, CreationTime, CreatorUserId
    )
    VALUES (
        @P1, ISNULL(@origFolder, @P2), @qDefId, NEWID(), @prio,
        @ref, @specData, @newDefer, @newDue, @newHasDue,
        @riskOld, 0, 0,
        @prevSecs + @elapsed, COALESCE(@ancestorId, @P3), @retryNum + 1,
        @enc, 0, @now, @creatorId
    );
    DECLARE @retryId bigint = CONVERT(bigint, SCOPE_IDENTITY());
    INSERT dbo.QueueItemEvents (
        TenantId, OrganizationUnitId, QueueDefinitionId, QueueItemId,
        TimeStamp, Action, Status, ReviewStatus, CreationTime, IsDeleted
    )
    VALUES (@P1, @P2, @qDefId, @retryId, @now, 0, 0, 0, @now, 0);
END
ELSE
BEGIN
    UPDATE dbo.QueueItems
    SET Status = 2,
        EndProcessing = @now,
        ProcessingExceptionType = ISNULL(@P5, 0),
        ProcessingExceptionReason = @P6,
        ProcessingExceptionDetails = @P7,
        ProcessingExceptionAssociatedImageFilePath = @P8,
        ProcessingExceptionCreationTime = @now,
        Output = @P9,
        AnalyticsData = @P10,
        Progress = COALESCE(@P11, Progress),
        LastModificationTime = @now
    WHERE TenantId = @P1 AND Id = @P3;

    INSERT dbo.QueueItemEvents (
        TenantId, OrganizationUnitId, QueueDefinitionId, QueueItemId,
        TimeStamp, Action, Status, ReviewStatus, CreationTime, IsDeleted
    )
    VALUES (@P1, @P2, @qDefId, @P3, @now, 2, 2, 0, @now, 0);
END;

COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
