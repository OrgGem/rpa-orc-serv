SELECT CAST(CASE WHEN u.Type=5 AND u.ExternalClientId COLLATE Latin1_General_100_BIN2=@P3 THEN 1 ELSE 0 END AS bit),
       CAST(CASE WHEN u.Type IN (0,1,2) AND u.[Key]=@P4 THEN 1 ELSE 0 END AS bit)
FROM dbo.Tenants AS t
JOIN dbo.OrganizationUnits AS f ON f.TenantId=t.Id AND f.[Key]=@P2 AND f.IsActive=1 AND f.IsDeleted=0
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
WHERE t.[Key]=CONVERT(nvarchar(36),@P1) AND t.IsActive=1 AND t.IsDeleted=0 AND f.ProvisionType=1
  AND (u.RestrictToPersonalWorkspace=0 OR (f.[Type]=1 AND EXISTS (
      SELECT 1 FROM dbo.UserOrganizationUnits AS pu
      WHERE pu.UserId=u.Id AND pu.TenantId=t.Id AND pu.OrganizationUnitId=f.Id AND pu.IsDeleted=0
  )))
  AND ((u.Type=5 AND u.ExternalClientId COLLATE Latin1_General_100_BIN2=@P3) OR (u.Type IN (0,1,2) AND u.[Key]=@P4))
  AND (
      EXISTS (
          SELECT 1 FROM dbo.UserOrganizationUnits AS a
          JOIN dbo.OrganizationUnits AS anc ON anc.Id=a.OrganizationUnitId AND anc.TenantId=t.Id AND anc.IsActive=1 AND anc.IsDeleted=0
           AND (anc.Id=f.Id OR f.Code LIKE anc.Code + N'.%')
          JOIN dbo.Roles AS r ON r.Id=a.RoleId AND (r.TenantId=t.Id OR r.TenantId IS NULL) AND r.IsDeleted=0 AND r.Type IN (0,2)
          JOIN dbo.Permissions AS p ON p.RoleId=r.Id AND (p.TenantId=t.Id OR p.TenantId IS NULL) AND p.UserId IS NULL
          WHERE a.UserId=prin.PrincipalId AND a.TenantId=t.Id
            AND a.IsDeleted=0 AND p.Name=@P5 AND p.IsGranted=1
      )
      OR (f.PermissionModel=0 AND EXISTS (
          SELECT 1 FROM dbo.UserRoles AS ur
          JOIN dbo.Roles AS r ON r.Id=ur.RoleId AND (r.TenantId=t.Id OR r.TenantId IS NULL) AND r.IsDeleted=0 AND r.Type IN (0,2)
          JOIN dbo.Permissions AS p ON p.RoleId=r.Id AND (p.TenantId=t.Id OR p.TenantId IS NULL) AND p.UserId IS NULL
          WHERE ur.UserId=prin.PrincipalId AND ur.TenantId=t.Id AND p.Name=@P5 AND p.IsGranted=1
      ))
  )
  AND NOT EXISTS (
      SELECT 1 FROM dbo.Permissions AS denial
      WHERE (denial.TenantId=t.Id OR denial.TenantId IS NULL) AND denial.Name=@P5 AND denial.IsGranted=0
        AND (
            denial.UserId IN (
                SELECT u.Id
                UNION
                SELECT g2.Id FROM dbo.Users AS g2
                WHERE u.Type IN (0,2) AND g2.TenantId=t.Id AND g2.Type=3 AND g2.IsActive=1 AND g2.IsDeleted=0
                  AND (LOWER(g2.UserName)=N'everyone' OR EXISTS (
                      SELECT 1 FROM [identity].Partitions AS ip
                      JOIN [identity].UserGroups AS ug ON ug.PartitionId=ip.Id AND ug.UserId=u.[Key] AND ug.GroupId=g2.[Key]
                      JOIN [identity].Groups AS ig ON ig.Id=ug.GroupId AND ig.PartitionId=ip.Id AND ig.IsDeleted=0
                      WHERE ip.GlobalId=TRY_CONVERT(uniqueidentifier,t.[Key])
                  ))
            )
            OR denial.RoleId IN (
                SELECT ar.RoleId FROM dbo.UserOrganizationUnits AS ar
                JOIN dbo.OrganizationUnits AS anc ON anc.Id=ar.OrganizationUnitId AND anc.TenantId=t.Id AND anc.IsDeleted=0
                 AND (anc.Id=f.Id OR f.Code LIKE anc.Code + N'.%')
                WHERE ar.UserId=prin.PrincipalId AND ar.TenantId=t.Id AND ar.IsDeleted=0
                UNION ALL
                SELECT ur.RoleId FROM dbo.UserRoles AS ur WHERE ur.UserId=prin.PrincipalId AND ur.TenantId=t.Id
            )
        )
  );
