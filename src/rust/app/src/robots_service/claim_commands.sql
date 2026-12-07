SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();

-- 1. Canceling commands for jobs currently assigned to this machine & host.
DECLARE @canceling TABLE (
    RobotKey uniqueidentifier, RobotName nvarchar(256), RobotUserName nvarchar(256),
    JobKey uniqueidentifier,
    ProcessKey uniqueidentifier,
    FolderId bigint,
    FullyQualifiedFolderName nvarchar(max),
    StopStrategy int
);

IF @P5 IN (0, 2)
BEGIN
    INSERT @canceling (RobotKey, RobotName, RobotUserName, JobKey, ProcessKey, FolderId, FullyQualifiedFolderName, StopStrategy)
    SELECT TRY_CONVERT(uniqueidentifier,bot.[Key]), bot.Name, bot.UserName, j.[Key],
           ISNULL(r.[Key], '00000000-0000-0000-0000-000000000000'),
           j.OrganizationUnitId,
           ISNULL(ou.FullyQualifiedName, N''),
           CASE WHEN j.State=3 THEN 2 ELSE ISNULL(j.StopStrategy, 1) END
    FROM dbo.Jobs j WITH (UPDLOCK, READPAST)
    JOIN dbo.Robots bot ON bot.Id=j.RobotId AND bot.TenantId=j.TenantId AND TRY_CONVERT(uniqueidentifier,bot.[Key]) IS NOT NULL
    LEFT JOIN dbo.Releases r ON r.Id=j.ReleaseId AND r.TenantId=j.TenantId
    LEFT JOIN dbo.OrganizationUnits ou ON ou.Id=j.OrganizationUnitId AND ou.TenantId=j.TenantId
    WHERE j.TenantId=@P1
      AND j.MachineId=@P2
      AND j.HostMachineName=@P3
      AND j.IsDeleted=0
      AND j.State IN (2, 3)
      AND (@P6 IS NULL OR j.[Key]=@P6);
END;

-- 2. Pending commands: claim up to available unattended runtime slots.
DECLARE @started TABLE (
    RobotKey uniqueidentifier, RobotName nvarchar(256), RobotUserName nvarchar(256),
    JobId bigint,
    JobKey uniqueidentifier,
    ProcessKey uniqueidentifier,
    FolderId bigint,
    FullyQualifiedFolderName nvarchar(max),
    PackageId nvarchar(max),
    PackageVersion nvarchar(max),
    ProcessName nvarchar(max),
    EntryPointPath nvarchar(1024),
    InputArguments nvarchar(max),
    TargetFramework int,
    RequiresUserInteraction bit,
    Source int,
    FeedId uniqueidentifier
);

IF @P5 IN (0, 1)
BEGIN
    DECLARE @busy int = (
        SELECT COUNT(*)
        FROM dbo.Jobs j WITH (UPDLOCK)
        WHERE j.TenantId=@P1
          AND j.MachineId=@P2
          AND j.IsDeleted=0
          AND (j.State IN (1, 2, 3) OR (j.State=0 AND j.HostMachineName IS NOT NULL AND j.HostMachineName <> @P3))
    );
    DECLARE @capacity int = CASE WHEN @P7 > @busy THEN @P7 - @busy ELSE 0 END;
    IF @capacity > 0
    BEGIN
        DECLARE @claimed TABLE (Id bigint PRIMARY KEY);
        ;WITH candidates AS (
            SELECT TOP (@capacity) j.Id, executor.RobotId
            FROM dbo.Jobs j WITH (UPDLOCK, READPAST)
            JOIN dbo.Releases r ON r.Id=j.ReleaseId AND r.TenantId=j.TenantId AND r.IsDeleted=0
            CROSS APPLY (
                SELECT TOP (1) bot.Id AS RobotId
                FROM dbo.MachineRobots mr
                JOIN dbo.Robots bot ON bot.Id=mr.RobotId AND bot.TenantId=mr.TenantId
                JOIN dbo.Users u ON u.Id=bot.UserId AND u.TenantId=bot.TenantId AND u.IsActive=1 AND u.IsDeleted=0
                JOIN dbo.RobotCredentials rc ON rc.RobotId=bot.Id AND rc.TenantId=bot.TenantId AND rc.IsDeleted=0
                WHERE mr.MachineId=@P2 AND mr.TenantId=j.TenantId AND mr.IsDeleted=0
                  AND mr.OrganizationUnitId=j.OrganizationUnitId
                  AND (bot.MachineId IS NULL OR bot.MachineId=@P2)
                  AND bot.Enabled=1 AND bot.IsDeleted=0 AND bot.Type=j.RuntimeType
                  AND (j.RobotId IS NULL OR j.RobotId=bot.Id)
                  AND TRY_CONVERT(uniqueidentifier, bot.[Key]) IS NOT NULL
                  AND rc.Type=4 AND j.RequiresUserInteraction=0
                  AND EXISTS (SELECT 1 FROM dbo.UserOrganizationUnits membership
                              WHERE membership.TenantId=u.TenantId AND membership.UserId=u.Id
                                AND membership.OrganizationUnitId=j.OrganizationUnitId AND membership.IsDeleted=0)
                ORDER BY bot.Id
            ) executor
            WHERE j.TenantId=@P1
              AND j.IsDeleted=0
              AND j.State=0
              AND (j.MachineId IS NULL OR (j.MachineId=@P2 AND (j.HostMachineName IS NULL OR j.HostMachineName=@P3)))
              AND (@P6 IS NULL OR j.[Key]=@P6)
              AND EXISTS (
                  SELECT 1 FROM dbo.MachineOrganizationUnits mou
                  WHERE mou.TenantId=@P1 AND mou.MachineId=@P2
                    AND mou.OrganizationUnitId=j.OrganizationUnitId AND mou.IsDeleted=0
              )
            ORDER BY ISNULL(j.SpecificPriorityValue, 45) DESC, j.CreationTime ASC, j.Id ASC
        )
        UPDATE j
        SET MachineId=@P2, RobotId=c.RobotId,
            HostMachineName=@P3,
            ServiceUserName=NULLIF(@P4, N''),
            LastModificationTime=@now
        OUTPUT inserted.Id INTO @claimed(Id)
        FROM dbo.Jobs j
        JOIN candidates c ON c.Id=j.Id;

        INSERT @started (
            RobotKey, RobotName, RobotUserName, JobId, JobKey, ProcessKey, FolderId, FullyQualifiedFolderName,
            PackageId, PackageVersion, ProcessName, EntryPointPath,
            InputArguments, TargetFramework, RequiresUserInteraction, Source, FeedId
        )
        SELECT CONVERT(uniqueidentifier,bot.[Key]), bot.Name, bot.UserName, j.Id,
               j.[Key],
               r.[Key],
               j.OrganizationUnitId,
               ISNULL(ou.FullyQualifiedName, N''),
               r.ProcessKey,
               ISNULL(rv.VersionNumber, N''),
               r.Name,
               COALESCE(j.EntryPointPath, ep.Path),
               j.InputArguments,
               j.TargetFramework,
               j.RequiresUserInteraction,
               j.Source,
               r.FeedId
        FROM @claimed c
        JOIN dbo.Jobs j ON j.Id=c.Id
        JOIN dbo.Robots bot ON bot.Id=j.RobotId AND bot.TenantId=j.TenantId
        JOIN dbo.Releases r ON r.Id=j.ReleaseId AND r.TenantId=j.TenantId
        LEFT JOIN dbo.ReleaseVersions rv ON rv.Id=j.ReleaseVersionId
        LEFT JOIN dbo.OrganizationUnits ou ON ou.Id=j.OrganizationUnitId AND ou.TenantId=j.TenantId
        LEFT JOIN dbo.PackageEntryPoints ep ON ep.Id=r.EntryPointId;
    END;
END;

COMMIT TRANSACTION;

SELECT
    ISNULL((SELECT LOWER(CONVERT(nvarchar(36), RobotKey)) AS RobotKey, RobotName, RobotUserName,
                   LOWER(CONVERT(nvarchar(36), JobKey)) AS JobKey,
                   LOWER(CONVERT(nvarchar(36), ProcessKey)) AS ProcessKey,
                   FolderId,
                   FullyQualifiedFolderName,
                   StopStrategy
            FROM @canceling FOR JSON PATH), N'[]') AS canceling,
    ISNULL((SELECT LOWER(CONVERT(nvarchar(36), RobotKey)) AS RobotKey, RobotName, RobotUserName,
                   LOWER(CONVERT(nvarchar(36), JobKey)) AS JobKey,
                   LOWER(CONVERT(nvarchar(36), ProcessKey)) AS ProcessKey,
                   FolderId,
                   FullyQualifiedFolderName,
                   PackageId,
                   PackageVersion,
                   ProcessName,
                   EntryPointPath,
                   InputArguments,
                   TargetFramework,
                   RequiresUserInteraction,
                   Source,
                   LOWER(CONVERT(nvarchar(36), FeedId)) AS FeedId
            FROM @started FOR JSON PATH, INCLUDE_NULL_VALUES), N'[]') AS started;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
