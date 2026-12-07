SELECT p.GlobalId AS PartitionId, c.AccessTokenLifetime, c.IncludeJwtId,
       context.ClaimCount, context.AccountId,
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
    SELECT s.Name AS ScopeName, r.Name AS ResourceName, r.AllowedAccessTokenSigningAlgorithms AS Algorithms
    FROM [identity].ClientScopes AS cs
    JOIN [identity].ApiScopes AS s ON s.Name COLLATE Latin1_General_100_BIN2 = cs.Scope AND s.Enabled = 1
    JOIN [identity].ApiResourceScopes AS ars ON ars.Scope COLLATE Latin1_General_100_BIN2 = s.Name
    JOIN [identity].ApiResources AS r ON r.Id = ars.ApiResourceId AND r.Enabled = 1 AND r.RequireResourceIndicator = 0
    WHERE cs.ClientId = c.Id
) AS allowed
WHERE c.ClientId COLLATE Latin1_General_100_BIN2 = @P1 AND DATALENGTH(c.ClientId) = DATALENGTH(@P1)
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
