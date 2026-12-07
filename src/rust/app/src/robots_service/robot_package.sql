-- Robot.S2S may read the process package pinned by its current assignment.
SELECT DISTINCT f.[Key] AS FolderKey
FROM dbo.Tenants t
JOIN dbo.Jobs j ON j.TenantId=t.Id AND j.IsDeleted=0 AND j.State IN (0,1,2,3)
JOIN dbo.OrganizationUnits f ON f.Id=j.OrganizationUnitId AND f.TenantId=t.Id AND f.IsDeleted=0 AND f.IsActive=1
JOIN dbo.Robots b ON b.Id=j.RobotId AND b.TenantId=t.Id AND b.IsDeleted=0 AND b.Enabled=1
JOIN dbo.Users u ON u.Id=b.UserId AND u.TenantId=t.Id AND u.Type=1 AND u.IsDeleted=0 AND u.IsActive=1
JOIN dbo.MachineRobots m ON m.RobotId=b.Id AND m.MachineId=j.MachineId AND m.TenantId=t.Id
    AND m.OrganizationUnitId=j.OrganizationUnitId AND m.IsDeleted=0
JOIN dbo.MachineOrganizationUnits a ON a.MachineId=m.MachineId AND a.TenantId=t.Id
    AND a.OrganizationUnitId=m.OrganizationUnitId AND a.IsDeleted=0
JOIN dbo.Releases r ON r.Id=j.ReleaseId AND r.TenantId=t.Id AND r.OrganizationUnitId=j.OrganizationUnitId AND r.IsDeleted=0
JOIN dbo.ReleaseVersions v ON v.Id=j.ReleaseVersionId AND v.ReleaseId=r.Id
JOIN [identity].Partitions p ON p.GlobalId=@P1 AND p.Status=0
JOIN [identity].ClientDetails d ON d.PartitionId=p.Id AND d.IsDeleted=0
JOIN [identity].Clients c ON c.Id=d.ClientId AND c.Enabled=1 AND c.NonEditable=1 AND c.ClientName=N'Robot.S2S'
WHERE t.[Key]=CONVERT(nvarchar(36),@P1) AND t.IsActive=1 AND t.IsDeleted=0
  AND u.[Key]=@P2 AND c.ClientId COLLATE Latin1_General_100_BIN2=@P3
  AND r.FeedId=@P4 AND (@P5=N'' OR r.ProcessKey=@P5) AND (@P6 IS NULL OR v.VersionNumber=@P6);
