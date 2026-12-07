SELECT CAST(CASE WHEN u.Type=5 AND u.ExternalClientId COLLATE Latin1_General_100_BIN2=@P3 THEN 1 ELSE 0 END AS bit),
       CAST(CASE WHEN u.Type IN (0,2) AND u.[Key]=@P4 THEN 1 ELSE 0 END AS bit)
FROM dbo.Tenants AS t
JOIN dbo.OrganizationUnits AS f ON f.TenantId=t.Id AND f.[Key]=@P2 AND f.IsActive=1 AND f.IsDeleted=0
JOIN dbo.Users AS u ON u.TenantId=t.Id AND u.IsActive=1 AND u.IsDeleted=0
WHERE t.[Key]=CONVERT(nvarchar(36),@P1) AND t.IsActive=1 AND t.IsDeleted=0 AND f.ProvisionType=1
  AND u.RestrictToPersonalWorkspace=0
  AND ((u.Type=5 AND u.ExternalClientId COLLATE Latin1_General_100_BIN2=@P3) OR (u.Type IN (0,2) AND u.[Key]=@P4))
  AND EXISTS (
      SELECT 1 FROM dbo.UserOrganizationUnits AS a
      JOIN dbo.Roles AS r ON r.Id=a.RoleId AND r.TenantId=t.Id AND r.IsDeleted=0 AND r.Type IN (0,2)
      JOIN dbo.Permissions AS p ON p.RoleId=r.Id AND p.TenantId=t.Id AND p.UserId IS NULL
      WHERE a.UserId=u.Id AND a.TenantId=t.Id AND a.OrganizationUnitId=f.Id
        AND a.IsDeleted=0 AND p.Name=@P5 AND p.IsGranted=1)
  AND NOT EXISTS (
      SELECT 1 FROM dbo.Permissions AS denial
      WHERE denial.TenantId=t.Id AND denial.Name=@P5 AND denial.IsGranted=0
        AND (denial.UserId=u.Id OR denial.RoleId IN (
            SELECT ar.RoleId FROM dbo.UserOrganizationUnits AS ar
            WHERE ar.UserId=u.Id AND ar.TenantId=t.Id AND ar.OrganizationUnitId=f.Id AND ar.IsDeleted=0
            UNION ALL SELECT ur.RoleId FROM dbo.UserRoles AS ur WHERE ur.UserId=u.Id AND ur.TenantId=t.Id)))
