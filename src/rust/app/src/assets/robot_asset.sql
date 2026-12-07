SELECT TOP (1)
    a.Id,
    a.Name,
    a.ValueScope,
    a.ValueType,
    a.Encrypted,
    CHOOSE(a.ValueType + 1, 'DBConnectionString', 'HttpConnectionString', 'Text', 'Bool', 'Integer', 'Credential', 'WindowsCredential', 'KeyValueList') AS ValueTypeName,
    v.Value
FROM dbo.AssetOrganizationUnits l
JOIN dbo.Assets a ON a.Id = l.AssetId AND a.TenantId = l.TenantId AND a.IsDeleted = 0
OUTER APPLY (
    SELECT TOP (1) av.Value
    FROM dbo.AssetValues av
    WHERE a.ValueScope = 0 AND a.Encrypted = 0 AND a.ValueType IN (2, 3, 4)
      AND av.AssetId = a.Id AND av.IsDeleted = 0
      AND av.RobotId IS NULL AND av.ReleaseId IS NULL AND av.MachineId IS NULL
      AND av.UserId IS NULL AND av.CredentialStoreId IS NULL AND av.ExternalName IS NULL
    ORDER BY av.Id
) v
WHERE l.TenantId = @P1 AND l.OrganizationUnitId = @P2 AND l.IsDeleted = 0 AND a.Name = @P3;
