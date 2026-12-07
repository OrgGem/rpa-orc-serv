SELECT rb.Subject AS RobotSubject, p.GlobalId AS PartitionId, c.AccessTokenLifetime, c.IncludeJwtId,
       context.ClaimCount, context.AccountId,
       tpl.TemplateCount, tpl.ClientTemplateType,
       allowed.ScopeName, allowed.ResourceName, allowed.Algorithms
FROM [identity].Clients AS c
JOIN [identity].ClientDetails AS d ON d.ClientId = c.Id AND d.IsDeleted = 0
JOIN [identity].Partitions AS p ON p.Id = d.PartitionId AND p.Status = 0
OUTER APPLY (
    SELECT COUNT_BIG(*) AS ClaimCount, MAX(cc.Value) AS AccountId
    FROM [identity].ClientClaims AS cc
    WHERE cc.ClientId = c.Id
      AND CONCAT(c.ClientClaimsPrefix, cc.Type) COLLATE Latin1_General_100_BIN2 = N'account_id'
) AS context
OUTER APPLY (
    SELECT COUNT_BIG(*) AS TemplateCount, MAX(cc.Value) AS ClientTemplateType
    FROM [identity].ClientClaims AS cc
    WHERE cc.ClientId = c.Id
      AND CONCAT(c.ClientClaimsPrefix, cc.Type) COLLATE Latin1_General_100_BIN2 = N'client_template_type'
) AS tpl
OUTER APPLY (
    SELECT s.Name AS ScopeName, r.Name AS ResourceName, r.AllowedAccessTokenSigningAlgorithms AS Algorithms
    FROM [identity].ClientScopes AS cs
    JOIN [identity].ApiScopes AS s ON s.Name COLLATE Latin1_General_100_BIN2 = cs.Scope AND s.Enabled = 1
    JOIN [identity].ApiResourceScopes AS ars ON ars.Scope COLLATE Latin1_General_100_BIN2 = s.Name
    JOIN [identity].ApiResources AS r ON r.Id = ars.ApiResourceId AND r.Enabled = 1 AND r.RequireResourceIndicator = 0
    WHERE cs.ClientId = c.Id
) AS allowed
OUTER APPLY (
    SELECT TRY_CONVERT(uniqueidentifier,MAX(CONVERT(nvarchar(36),u.[Key]))) AS Subject
    FROM [identity].ClientSecrets sec
    JOIN dbo.Tenants t ON TRY_CONVERT(uniqueidentifier,t.[Key])=p.GlobalId AND t.IsActive=1 AND t.IsDeleted=0
    JOIN dbo.Robots b ON b.TenantId=t.Id AND b.Enabled=1 AND b.IsDeleted=0 AND b.Type=2
    JOIN dbo.Users u ON u.Id=b.UserId AND u.TenantId=t.Id AND u.Type=1 AND u.IsActive=1 AND u.IsDeleted=0
    WHERE c.ClientName=N'Robot.S2S' AND c.NonEditable=1 AND sec.ClientId=c.Id AND sec.Type=N'SharedSecret'
      AND sec.Description=CONCAT('RobotAccount:',b.Id)
      AND (sec.Expiration IS NULL OR sec.Expiration>SYSUTCDATETIME())
      AND ((sec.Value COLLATE Latin1_General_100_BIN2=@P2 AND DATALENGTH(sec.Value)=DATALENGTH(@P2))
        OR (sec.Value COLLATE Latin1_General_100_BIN2=@P3 AND DATALENGTH(sec.Value)=DATALENGTH(@P3)))
    HAVING COUNT_BIG(*)=1
) rb
WHERE c.ClientId COLLATE Latin1_General_100_BIN2 = @P1 AND DATALENGTH(c.ClientId) = DATALENGTH(@P1)
  AND (ISNULL(c.ClientName,N'')<>N'Robot.S2S' OR rb.Subject IS NOT NULL)
  AND c.Enabled = 1 AND c.ProtocolType = N'oidc' AND c.RequireClientSecret = 1
  AND c.AccessTokenType = 0 AND c.AccessTokenLifetime > 0
  AND EXISTS (SELECT 1 FROM [identity].ClientGrantTypes AS g WHERE g.ClientId = c.Id AND g.GrantType = N'client_credentials')
  AND EXISTS (
      SELECT 1 FROM [identity].ClientSecrets AS sec
      WHERE sec.ClientId = c.Id AND sec.Type = N'SharedSecret'
        AND (sec.Expiration IS NULL OR sec.Expiration > SYSUTCDATETIME())
        AND ((sec.Value COLLATE Latin1_General_100_BIN2 = @P2 AND DATALENGTH(sec.Value) = DATALENGTH(@P2))
          OR (sec.Value COLLATE Latin1_General_100_BIN2 = @P3 AND DATALENGTH(sec.Value) = DATALENGTH(@P3)))
  );
