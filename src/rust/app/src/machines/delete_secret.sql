SET NOCOUNT ON;
DELETE cs
FROM [identity].ClientSecrets cs
JOIN [identity].Clients c ON c.Id = cs.ClientId
JOIN dbo.Machines m ON LOWER(CONVERT(nvarchar(36), m.[Key])) = c.ClientId
WHERE m.TenantId = @P1 AND m.IsDeleted = 0 AND cs.Id = @P2;
SELECT CAST(@@ROWCOUNT AS int) AS deleted;
