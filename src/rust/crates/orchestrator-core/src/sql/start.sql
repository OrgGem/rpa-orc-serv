SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @tenant int, @release bigint, @version bigint, @releasePriority int, @releaseSpecific int,
        @framework int, @entry nvarchar(512), @interactive bit, @eligible bit, @payload nvarchar(max);
DECLARE @created TABLE (Id bigint PRIMARY KEY);
DECLARE @defaults nvarchar(max), @arguments nvarchar(max) = @P8;
DECLARE @now datetime=GETUTCDATE();
SELECT @tenant=t.Id, @release=r.Id, @version=v.Id, @framework=r.TargetFramework, @entry=e.Path,
       @releasePriority=r.JobPriority, @releaseSpecific=r.SpecificPriorityValue, @interactive=r.RequiresUserInteraction,
       @defaults=NULLIF(r.InputArguments, ''),
       @eligible=CASE WHEN f.ProvisionType=1 AND r.ProcessType=1 AND r.Unattended=1
                           AND ISNULL(r.IsAttended,0)=0
                           AND v.Id IS NOT NULL AND ISNULL(r.ProcessSettings,'') IN ('','{}')
                      THEN 1 ELSE 0 END
FROM dbo.Tenants t
JOIN dbo.OrganizationUnits f ON f.TenantId=t.Id AND f.Id=@P2 AND f.IsActive=1 AND f.IsDeleted=0
JOIN dbo.Releases r WITH (HOLDLOCK) ON r.TenantId=t.Id AND r.OrganizationUnitId=f.Id AND r.IsDeleted=0
LEFT JOIN dbo.PackageEntryPoints e ON e.Id=r.EntryPointId
OUTER APPLY (SELECT TOP (1) rv.Id FROM dbo.ReleaseVersions rv WITH (HOLDLOCK)
             WHERE rv.ReleaseId=r.Id AND rv.IsDeleted=0 ORDER BY rv.CreationTime DESC, rv.Id DESC) v
WHERE t.[Key]=@P1 AND t.IsActive=1 AND t.IsDeleted=0 AND r.[Key]=CONVERT(uniqueidentifier,@P3);
IF @release IS NULL OR @eligible=0
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CASE WHEN @release IS NULL THEN 1 ELSE 2 END AS status;
    RETURN;
END;
-- A job overrides individual top-level arguments. Nested values belong to the argument as a whole.
IF @defaults IS NOT NULL AND @defaults <> N'{}'
BEGIN
    IF NULLIF(@arguments, '') IS NULL OR @arguments=N'{}'
        SET @arguments=@defaults;
    ELSE
    BEGIN
        WITH effective AS (
            SELECT [key], value, type FROM OPENJSON(@arguments)
            UNION ALL
            SELECT d.[key], d.value, d.type FROM OPENJSON(@defaults) d
            WHERE NOT EXISTS (SELECT 1 FROM OPENJSON(@arguments) j WHERE j.[key]=d.[key])
        )
        SELECT @arguments=CONCAT(N'{', STRING_AGG(
            CONCAT(CAST(N'"' AS nvarchar(max)), STRING_ESCAPE([key],'json'), N'":',
                CASE type WHEN 0 THEN N'null' WHEN 1 THEN CONCAT(N'"',STRING_ESCAPE(value,'json'),N'"')
                          ELSE value END), N','), N'}')
        FROM effective;
    END;
END;
IF DATALENGTH(@arguments) > 20000
BEGIN
    ROLLBACK TRANSACTION;
    SELECT 3 AS status;
    RETURN;
END;
WITH digits(n) AS (SELECT n FROM (VALUES (0),(1),(2),(3),(4),(5),(6),(7),(8),(9)) d(n))
INSERT dbo.Jobs (TenantId,OrganizationUnitId,[Key],State,ReleaseId,Source,StartingScheduleId,BatchExecutionKey,Type,
                 InputArguments,IsDeleted,CreationTime,EntryPointPath,JobPriority,RuntimeType,
                 RequiresUserInteraction,Reference,ProcessType,ResumeOnSameContext,TargetFramework,
                 SpecificPriorityValue,ReleaseVersionId)
OUTPUT inserted.Id INTO @created(Id)
SELECT TOP (@P5) @tenant,@P2,NEWID(),0,@release,@P12,@P11,CONVERT(uniqueidentifier,@P4),0,
       @arguments,0,@now,@entry,ISNULL(@P6,@releasePriority),2,@interactive,ISNULL(@P9,''),1,@P10,
       @framework,COALESCE(@P7,@releaseSpecific,CASE @releasePriority WHEN -1 THEN 25 WHEN 1 THEN 65 ELSE 45 END),@version
FROM digits a CROSS JOIN digits b CROSS JOIN digits c CROSS JOIN digits d;
INSERT dbo.JobEvents (TenantId,OrganizationUnitId,ReleaseId,JobId,Action,State,CreationTime)
SELECT @tenant,@P2,@release,Id,1,0,@now FROM @created;
