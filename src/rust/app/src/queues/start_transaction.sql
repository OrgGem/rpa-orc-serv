SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();
DECLARE @definition bigint = NULL, @origin bigint = NULL, @encrypted bit = 0;
SELECT @definition = d.Id, @origin = d.OrganizationUnitId, @encrypted = d.Encrypted
FROM dbo.QueueOrganizationUnits l WITH (HOLDLOCK)
JOIN dbo.QueueDefinitions d WITH (HOLDLOCK)
  ON d.Id = l.QueueDefinitionId AND d.TenantId = l.TenantId AND d.IsDeleted = 0
WHERE l.TenantId = @P1 AND l.OrganizationUnitId = @P2 AND l.QueueName = @P3 AND l.IsDeleted = 0;

IF @definition IS NULL
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(1 AS int) AS status, CAST(NULL AS bigint) AS id;
    RETURN;
END;
IF @encrypted = 1
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(2 AS int) AS status, CAST(NULL AS bigint) AS id;
    RETURN;
END;

DECLARE @robotId bigint = NULL;
IF @P4 IS NOT NULL
    SELECT TOP 1 @robotId = Id FROM dbo.Robots WHERE TenantId = @P1 AND [Key] = @P4 AND IsDeleted = 0;

DECLARE @item bigint = NULL;
DECLARE @escRef nvarchar(256) = CASE
    WHEN @P5 IS NULL THEN NULL
    ELSE REPLACE(REPLACE(REPLACE(@P5, N'[', N'[[]'), N'%', N'[%]'), N'_', N'[_]') + N'%'
END;

SELECT TOP (1) @item = qi.Id
FROM dbo.QueueItems qi WITH (UPDLOCK, READPAST, ROWLOCK)
WHERE qi.TenantId = @P1
  AND qi.QueueDefinitionId = @definition
  AND qi.IsDeleted = 0
  AND qi.Status = 0
  AND (qi.DeferDate IS NULL OR qi.DeferDate <= @now)
  AND (
      @P5 IS NULL
      OR (@P6 = 0 AND qi.Reference = @P5)
      OR (@P6 = 1 AND qi.Reference LIKE @escRef)
  )
ORDER BY
    CASE WHEN qi.DueDate IS NULL THEN 1 ELSE 0 END ASC,
    qi.DueDate ASC,
    qi.Priority ASC,
    qi.Id ASC;

IF @item IS NOT NULL
BEGIN
    UPDATE dbo.QueueItems
    SET Status = 1,
        StartProcessing = @now,
        RobotId = COALESCE(@robotId, RobotId),
        LastModificationTime = @now
    WHERE Id = @item AND TenantId = @P1;

    INSERT dbo.QueueItemEvents (
        TenantId, OrganizationUnitId, QueueDefinitionId, QueueItemId,
        TimeStamp, Action, Status, ReviewStatus, CreationTime, IsDeleted
    )
    VALUES (@P1, @P2, @definition, @item, @now, 0, 1, 0, @now, 0);

    COMMIT TRANSACTION;
    SELECT CAST(0 AS int) AS status, @item AS id;
    RETURN;
END;

IF @P7 IS NOT NULL
BEGIN
    DECLARE @due datetime = CONVERT(datetime2(7), @P9, 126);
    INSERT dbo.QueueItems (
        TenantId, OrganizationUnitId, QueueDefinitionId, [Key], Priority,
        Reference, SpecificData, DeferDate, DueDate, HasDueDate,
        Status, ReviewStatus, StartProcessing, RobotId,
        SecondsInPreviousAttempts, RetryNumber, Encrypted, IsDeleted, CreationTime
    )
    VALUES (
        @P1, ISNULL(@origin, @P2), @definition, NEWID(), 1,
        @P5, @P7, CONVERT(datetime2(7), @P8, 126), @due,
        CASE WHEN @due IS NULL THEN 0 ELSE 1 END,
        1, 0, @now, @robotId,
        0, 0, 0, 0, @now
    );
    SET @item = CONVERT(bigint, SCOPE_IDENTITY());
    INSERT dbo.QueueItemEvents (
        TenantId, OrganizationUnitId, QueueDefinitionId, QueueItemId,
        TimeStamp, Action, Status, ReviewStatus, CreationTime, IsDeleted
    )
    VALUES (@P1, @P2, @definition, @item, @now, 0, 1, 0, @now, 0);

    COMMIT TRANSACTION;
    SELECT CAST(0 AS int) AS status, @item AS id;
    RETURN;
END;

COMMIT TRANSACTION;
SELECT CAST(3 AS int) AS status, CAST(NULL AS bigint) AS id;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
