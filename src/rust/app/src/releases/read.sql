SET NOCOUNT ON;
DECLARE @matched TABLE (Id bigint PRIMARY KEY);
INSERT @matched SELECT r.Id FROM dbo.Releases r
WHERE r.TenantId=@P1 AND r.OrganizationUnitId=@P2 AND r.IsDeleted=0
  AND (@P3 IS NULL OR r.Id=@P3) AND (@P4 IS NULL OR r.Id=@P4)
  AND (@P5 IS NULL OR r.[Key]=@P5) AND (@P6 IS NULL OR r.Name=@P6)
  AND (@P7 IS NULL OR r.ProcessKey=@P7);
SELECT (SELECT COUNT_BIG(*) FROM @matched) AS total, COALESCE((
  SELECT r.Id,LOWER(CONVERT(char(36),r.[Key])) AS [Key],r.Name,r.Description,r.ProcessKey,
         v.VersionNumber AS ProcessVersion,r.EnvironmentId,env.Name AS EnvironmentName,r.EntryPointId,
         CASE r.ProcessType WHEN 0 THEN 'Undefined' WHEN 1 THEN 'Process' WHEN 5 THEN 'TestAutomationProcess' END AS ProcessType,
         r.SupportsMultipleEntryPoints,r.RequiresUserInteraction,r.IsAttended,r.AutomationHubIdeaUrl,r.AutoUpdate,
         CASE r.JobPriority WHEN -1 THEN 'Low' WHEN 0 THEN 'Normal' WHEN 1 THEN 'High' END AS JobPriority,
         r.SpecificPriorityValue,r.OrganizationUnitId,f.FullyQualifiedName AS OrganizationUnitFullyQualifiedName,
         CASE r.TargetFramework WHEN 0 THEN 'Legacy' WHEN 1 THEN 'Windows' WHEN 2 THEN 'Portable' END AS TargetFramework,
         CASE r.RobotSize WHEN 10 THEN 'Small' WHEN 20 THEN 'Standard' WHEN 30 THEN 'Medium' WHEN 40 THEN 'Large' END AS RobotSize,
         CASE r.RemoteControlAccess WHEN 0 THEN 'None' WHEN 1 THEN 'ReadOnly' WHEN 2 THEN 'Full' END AS RemoteControlAccess,
         LOWER(CONVERT(char(36),r.FeedId)) AS FeedId,r.InputArguments,
         CONVERT(varchar(23),r.LastModificationTime,126)+'Z' AS LastModificationTime,r.LastModifierUserId,
         CONVERT(varchar(23),r.CreationTime,126)+'Z' AS CreationTime,r.CreatorUserId
  FROM dbo.Releases r JOIN @matched m ON m.Id=r.Id
    JOIN dbo.OrganizationUnits f ON f.TenantId=r.TenantId AND f.Id=r.OrganizationUnitId AND f.IsDeleted=0
    LEFT JOIN dbo.Environments env ON env.TenantId=r.TenantId AND env.Id=r.EnvironmentId AND env.IsDeleted=0
    OUTER APPLY (SELECT TOP (1) rv.VersionNumber FROM dbo.ReleaseVersions rv
                 WHERE rv.ReleaseId=r.Id AND rv.IsDeleted=0 ORDER BY rv.CreationTime DESC,rv.Id DESC) v
  WHERE @P9>0 AND r.IsDeleted=0 AND r.TenantId=@P1 AND r.OrganizationUnitId=@P2
  ORDER BY r.Id OFFSET @P8 ROWS FETCH NEXT (CASE WHEN @P9>0 THEN @P9 ELSE 1 END) ROWS ONLY
  FOR JSON PATH,INCLUDE_NULL_VALUES
),N'[]') AS items;
