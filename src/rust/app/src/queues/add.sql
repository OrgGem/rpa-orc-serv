-- Called inside the request transaction. Keep the registry, transaction and event atomic.
DECLARE @definition bigint,@origin bigint,@unique bit,@encrypted bit,@schema nvarchar(max),
        @sla int,@riskSla int,@user bigint,@item bigint,@now datetime=GETUTCDATE();
SELECT @definition=d.Id,@origin=d.OrganizationUnitId,@unique=d.EnforceUniqueReference,
       @encrypted=d.Encrypted,@schema=d.SpecificDataJsonSchema,@sla=d.SlaInMinutes,@riskSla=d.RiskSlaInMinutes
FROM dbo.QueueOrganizationUnits l WITH (HOLDLOCK)
JOIN dbo.QueueDefinitions d WITH (HOLDLOCK) ON d.Id=l.QueueDefinitionId AND d.TenantId=l.TenantId AND d.IsDeleted=0
WHERE l.TenantId=@P1 AND l.OrganizationUnitId=@P2 AND l.QueueName=@P3 AND l.IsDeleted=0;
IF @definition IS NULL THROW 50101,'Queue not found.',1;
-- Queue-driven schedules and registered added-event webhooks need the Orchestrator workers.
IF @origin IS NULL THROW 50105,'The queue has no originating folder.',1;
IF @encrypted=1 OR NULLIF(@schema,N'') IS NOT NULL
    OR EXISTS(SELECT 1 FROM dbo.ProcessSchedules WITH (HOLDLOCK) WHERE TenantId=@P1 AND QueueDefinitionId=@definition
                     AND IsDeleted=0 AND Enabled=1)
    OR EXISTS(SELECT 1 FROM dbo.Webhooks w WITH (HOLDLOCK) WHERE w.TenantId=@P1 AND w.Enabled=1 AND w.IsDeleted=0 AND
              (w.SubscribeToAllEvents=1 OR EXISTS(SELECT 1 FROM dbo.WebhookEvents we WITH (HOLDLOCK) WHERE we.WebhookId=w.Id
                                                  AND we.EventType=N'queueItem.added')))
    THROW 50102,'This queue requires an unsupported admission service.',1;
SELECT TOP (1) @user=u.Id FROM dbo.Users u WHERE u.TenantId=@P1 AND u.IsDeleted=0 AND u.IsActive=1 AND
    ((@P11 IS NOT NULL AND u.Type IN(0,2) AND u.[Key]=@P11) OR
     (@P11 IS NULL AND u.Type=5 AND u.ExternalClientId COLLATE Latin1_General_100_BIN2=@P10))
ORDER BY u.Id;
IF @user IS NULL THROW 50103,'Actor unavailable.',1;
IF @unique=1
BEGIN
    IF @P5 IS NULL OR @P5=N'' THROW 50104,'A reference is required.',1;
    INSERT dbo.QueueItemUniqueReferences (TenantId,QueueDefinitionId,Reference) VALUES (@P1,@definition,@P5);
END;
DECLARE @due datetime=CONVERT(datetime2(7),@P8,126),@risk datetime=CONVERT(datetime2(7),@P9,126);
IF @sla<>0
BEGIN
    SET @due=COALESCE(@due,DATEADD(minute,@sla,@now));
    IF @risk IS NULL AND @riskSla>0 SET @risk=DATEADD(minute,@riskSla,@now);
END;
INSERT dbo.QueueItems (TenantId,OrganizationUnitId,QueueDefinitionId,[Key],Priority,Reference,SpecificData,
    DeferDate,DueDate,HasDueDate,RiskSlaDate,Status,ReviewStatus,SecondsInPreviousAttempts,RetryNumber,
    Encrypted,IsDeleted,CreationTime,CreatorUserId)
VALUES (@P1,@origin,@definition,NEWID(),CASE WHEN @sla<>0 THEN 0 ELSE @P4 END,@P5,@P6,
    CONVERT(datetime2(7),@P7,126),@due,CASE WHEN @due IS NULL THEN 0 ELSE 1 END,@risk,0,0,0,0,0,0,@now,@user);
SET @item=CONVERT(bigint,SCOPE_IDENTITY());
INSERT dbo.QueueItemEvents (TenantId,OrganizationUnitId,QueueDefinitionId,QueueItemId,TimeStamp,Action,
    Status,ReviewStatus,CreationTime,UserId,CreatorUserId,ExternalClientId,IsDeleted)
VALUES (@P1,@P2,@definition,@item,@now,1,0,0,@now,@user,@user,@P10,0);
SELECT @item AS Id;
