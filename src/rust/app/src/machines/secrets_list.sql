IF NOT EXISTS (
    SELECT 1 FROM dbo.Machines
    WHERE TenantId = @P1 AND IsDeleted = 0 AND LOWER(CONVERT(nvarchar(36), [Key])) = LOWER(@P2)
)
BEGIN
    SELECT CAST(1 AS int) AS status, N'[]' AS items;
    RETURN;
END;

SELECT
    CAST(0 AS int) AS status,
    ISNULL((
        SELECT
            CAST(cs.Id AS bigint) AS id,
            ISNULL(cs.Description, N'***') AS [secret],
            CONVERT(nvarchar(40), cs.Created, 127) + N'Z' AS creationTime
        FROM [identity].Clients c
        JOIN [identity].ClientSecrets cs ON cs.ClientId = c.Id AND cs.[Type] = N'SharedSecret'
        WHERE c.ClientId = LOWER(@P2)
        ORDER BY cs.Id ASC
        FOR JSON PATH
    ), N'[]') AS items;
