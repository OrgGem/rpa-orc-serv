SELECT s.Name AS ScopeName
FROM [identity].ApiResources AS r
LEFT JOIN [identity].ApiResourceScopes AS a ON a.ApiResourceId = r.Id
LEFT JOIN [identity].ApiScopes AS s ON s.Name COLLATE Latin1_General_100_BIN2 = a.Scope AND s.Enabled = 1
WHERE r.Enabled = 1 AND r.Name COLLATE Latin1_General_100_BIN2 = @P1 AND DATALENGTH(r.Name) = DATALENGTH(@P1)
  AND EXISTS (
      SELECT 1 FROM [identity].ApiResourceSecrets AS sec
      WHERE sec.ApiResourceId = r.Id AND sec.Type = N'SharedSecret'
        AND (sec.Expiration IS NULL OR sec.Expiration > SYSUTCDATETIME())
        AND ((sec.Value COLLATE Latin1_General_100_BIN2 = @P2 AND DATALENGTH(sec.Value) = DATALENGTH(@P2))
          OR (sec.Value COLLATE Latin1_General_100_BIN2 = @P3 AND DATALENGTH(sec.Value) = DATALENGTH(@P3)))
  );
