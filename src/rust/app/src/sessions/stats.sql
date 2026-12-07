SELECT
    SUM(CASE WHEN IsUnresponsive=0 AND State=0 THEN 1 ELSE 0 END) AS Available,
    SUM(CASE WHEN IsUnresponsive=0 AND State=1 THEN 1 ELSE 0 END) AS Busy,
    SUM(CASE WHEN IsUnresponsive=0 AND State=2 THEN 1 ELSE 0 END) AS Disconnected,
    SUM(CASE WHEN IsUnresponsive=1 THEN 1 ELSE 0 END) AS Unresponsive
FROM dbo.Sessions
WHERE TenantId=@P1 AND IsDeleted=0;
