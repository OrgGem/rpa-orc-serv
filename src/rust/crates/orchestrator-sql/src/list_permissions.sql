;WITH TargetUser AS (
    SELECT t.Id AS TenantId, t.[Key] AS TenantKey, u.Id AS UserId, u.[Key] AS UserKey, u.Type AS UserType
    FROM dbo.Tenants AS t
    JOIN dbo.Users AS u ON u.TenantId=t.Id AND u.IsActive=1 AND u.IsDeleted=0
    WHERE t.[Key]=CONVERT(nvarchar(36),@P1) AND t.IsActive=1 AND t.IsDeleted=0
      AND (
          (@P4 IS NOT NULL AND u.Type IN (0,2) AND u.[Key]=@P4)
          OR (@P4 IS NULL AND @P3 IS NOT NULL AND u.Type=5 AND u.ExternalClientId COLLATE Latin1_General_100_BIN2=@P3)
      )
),
Principals AS (
    SELECT tu.TenantId, tu.UserId AS PrincipalId FROM TargetUser AS tu
    UNION
    SELECT tu.TenantId, grp.Id AS PrincipalId
    FROM TargetUser AS tu
    JOIN dbo.Users AS grp ON grp.TenantId=tu.TenantId AND grp.Type=3 AND grp.IsActive=1 AND grp.IsDeleted=0
    WHERE tu.UserType IN (0,2)
      AND (
          LOWER(grp.UserName)=N'everyone'
          OR EXISTS (
              SELECT 1 FROM [identity].Partitions AS ip
              JOIN [identity].UserGroups AS ug ON ug.PartitionId=ip.Id AND ug.UserId=tu.UserKey AND ug.GroupId=grp.[Key]
              JOIN [identity].Groups AS ig ON ig.Id=ug.GroupId AND ig.PartitionId=ip.Id AND ig.IsDeleted=0
              WHERE ip.GlobalId=TRY_CONVERT(uniqueidentifier,tu.TenantKey)
          )
      )
),
Granted AS (
    SELECT DISTINCT p.Name
    FROM Principals AS pr
    JOIN dbo.UserRoles AS ur ON ur.UserId=pr.PrincipalId AND ur.TenantId=pr.TenantId
    JOIN dbo.Roles AS r ON r.Id=ur.RoleId AND (r.TenantId=pr.TenantId OR r.TenantId IS NULL) AND r.IsDeleted=0
     AND ((@P2 IS NULL AND r.Type IN (0,1)) OR (@P2 IS NOT NULL AND r.Type IN (0,2) AND EXISTS (
         SELECT 1 FROM dbo.OrganizationUnits AS tf WHERE tf.Id=@P2 AND tf.TenantId=pr.TenantId AND tf.IsDeleted=0 AND tf.PermissionModel=0
     )))
    JOIN dbo.Permissions AS p ON p.RoleId=r.Id AND (p.TenantId=pr.TenantId OR p.TenantId IS NULL) AND p.UserId IS NULL AND p.IsGranted=1
    UNION
    SELECT DISTINCT p.Name
    FROM Principals AS pr
    JOIN dbo.Permissions AS p ON p.UserId=pr.PrincipalId AND (p.TenantId=pr.TenantId OR p.TenantId IS NULL) AND p.IsGranted=1
    WHERE @P2 IS NULL
    UNION
    SELECT DISTINCT p.Name
    FROM Principals AS pr
    JOIN dbo.OrganizationUnits AS tf ON tf.Id=@P2 AND tf.TenantId=pr.TenantId AND tf.IsActive=1 AND tf.IsDeleted=0
    JOIN dbo.OrganizationUnits AS anc ON anc.TenantId=pr.TenantId AND anc.IsActive=1 AND anc.IsDeleted=0
     AND (anc.Id=tf.Id OR tf.Code LIKE anc.Code + N'.%')
    JOIN dbo.UserOrganizationUnits AS a ON a.UserId=pr.PrincipalId AND a.TenantId=pr.TenantId AND a.OrganizationUnitId=anc.Id AND a.IsDeleted=0
    JOIN dbo.Roles AS r ON r.Id=a.RoleId AND (r.TenantId=pr.TenantId OR r.TenantId IS NULL) AND r.IsDeleted=0 AND r.Type IN (0,2)
    JOIN dbo.Permissions AS p ON p.RoleId=r.Id AND (p.TenantId=pr.TenantId OR p.TenantId IS NULL) AND p.UserId IS NULL AND p.IsGranted=1
    WHERE @P2 IS NOT NULL
),
Denied AS (
    SELECT DISTINCT d.Name
    FROM Principals AS pr
    JOIN dbo.Permissions AS d ON (d.TenantId=pr.TenantId OR d.TenantId IS NULL) AND d.IsGranted=0
    WHERE d.UserId=pr.PrincipalId
       OR d.RoleId IN (
           SELECT ur.RoleId FROM dbo.UserRoles AS ur WHERE ur.UserId=pr.PrincipalId AND ur.TenantId=pr.TenantId
           UNION ALL
           SELECT a.RoleId FROM dbo.UserOrganizationUnits AS a
           JOIN dbo.OrganizationUnits AS tf ON tf.Id=@P2 AND tf.TenantId=pr.TenantId AND tf.IsDeleted=0
           JOIN dbo.OrganizationUnits AS anc ON anc.TenantId=pr.TenantId AND anc.IsDeleted=0 AND (anc.Id=tf.Id OR tf.Code LIKE anc.Code + N'.%')
           WHERE @P2 IS NOT NULL AND a.UserId=pr.PrincipalId AND a.TenantId=pr.TenantId AND a.OrganizationUnitId=anc.Id AND a.IsDeleted=0
       )
)
SELECT Name FROM Granted
WHERE Name NOT IN (SELECT Name FROM Denied)
ORDER BY Name;
