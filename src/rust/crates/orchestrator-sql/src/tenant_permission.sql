SELECT t.Id,
       CAST(CASE WHEN u.Type=5 AND u.ExternalClientId COLLATE Latin1_General_100_BIN2=@P2 THEN 1 ELSE 0 END AS bit),
       CAST(CASE WHEN u.Type IN (0,2) AND u.[Key]=@P3 THEN 1 ELSE 0 END AS bit)
FROM dbo.Tenants AS t
JOIN dbo.Users AS u ON u.TenantId=t.Id AND u.IsActive=1 AND u.IsDeleted=0
CROSS APPLY (
    SELECT u.Id AS PrincipalId
    UNION
    SELECT grp.Id AS PrincipalId
    FROM dbo.Users AS grp
    WHERE u.Type IN (0,2)
      AND grp.TenantId=t.Id AND grp.Type=3 AND grp.IsActive=1 AND grp.IsDeleted=0
      AND (
          LOWER(grp.UserName)=N'everyone'
          OR EXISTS (
              SELECT 1 FROM [identity].Partitions AS ip
              JOIN [identity].UserGroups AS ug ON ug.PartitionId=ip.Id AND ug.UserId=u.[Key] AND ug.GroupId=grp.[Key]
              JOIN [identity].Groups AS ig ON ig.Id=ug.GroupId AND ig.PartitionId=ip.Id AND ig.IsDeleted=0
              WHERE ip.GlobalId=TRY_CONVERT(uniqueidentifier,t.[Key])
          )
      )
) AS prin
WHERE t.[Key]=CONVERT(nvarchar(36),@P1) AND t.IsActive=1 AND t.IsDeleted=0
  AND ((u.Type=5 AND u.ExternalClientId COLLATE Latin1_General_100_BIN2=@P2) OR (u.Type IN (0,2) AND u.[Key]=@P3))
  AND (
      EXISTS (
          SELECT 1 FROM dbo.UserRoles AS ur
          JOIN dbo.Roles AS r ON r.Id=ur.RoleId AND (r.TenantId=t.Id OR r.TenantId IS NULL) AND r.IsDeleted=0 AND r.Type IN (0,1)
          JOIN dbo.Permissions AS p ON p.RoleId=r.Id AND (p.TenantId=t.Id OR p.TenantId IS NULL) AND p.UserId IS NULL
          WHERE ur.UserId=prin.PrincipalId AND ur.TenantId=t.Id AND p.Name=@P4 AND p.IsGranted=1)
      OR EXISTS (
          SELECT 1 FROM dbo.Permissions AS p
          WHERE (p.TenantId=t.Id OR p.TenantId IS NULL) AND p.UserId=prin.PrincipalId AND p.Name=@P4 AND p.IsGranted=1)
  )
  AND NOT EXISTS (
      SELECT 1 FROM dbo.Permissions AS denial
      WHERE (denial.TenantId=t.Id OR denial.TenantId IS NULL) AND denial.Name=@P4 AND denial.IsGranted=0
        AND (
            denial.UserId=prin.PrincipalId
            OR denial.RoleId IN (
                SELECT ur.RoleId FROM dbo.UserRoles AS ur WHERE ur.UserId=prin.PrincipalId AND ur.TenantId=t.Id
            )
        )
  );
