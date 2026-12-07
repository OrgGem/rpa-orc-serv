SELECT (
    SELECT a.[Key],a.Name,a.CanBeDeleted,
           CASE a.ValueScope WHEN 0 THEN 'Global' WHEN 1 THEN 'PerRobot' END AS ValueScope,
           CHOOSE(a.ValueType+1,'DBConnectionString','HttpConnectionString','Text','Bool','Integer','Credential','WindowsCredential','KeyValueList') AS ValueType,
           v.Value, CASE WHEN a.ValueType=2 THEN v.Value ELSE N'' END AS StringValue,
           CONVERT(bit,CASE WHEN a.ValueType<>3 THEN 0 WHEN LOWER(LTRIM(RTRIM(v.Value)))='true' THEN 1
                            WHEN LOWER(LTRIM(RTRIM(v.Value)))='false' THEN 0 END) AS BoolValue,
           CASE WHEN a.ValueType=4 THEN TRY_CONVERT(int,NULLIF(LTRIM(RTRIM(v.Value)),'')) ELSE 0 END AS IntValue,
           N'' AS CredentialUsername,N'' AS CredentialPassword,N'' AS ExternalName,
           CAST(NULL AS bigint) AS CredentialStoreId, JSON_QUERY('[]') AS KeyValueList,
           CONVERT(bit,CASE WHEN DATALENGTH(v.Value)>0 THEN 1 ELSE 0 END) AS HasDefaultValue,
           a.Description,JSON_QUERY('[]') AS RobotValues,JSON_QUERY('[]') AS UserValues,
           JSON_QUERY(COALESCE((SELECT tag.Name,tag.DisplayName,tag.Value,tag.DisplayValue FROM dbo.AssetTags atag
             JOIN dbo.Tags tag ON tag.Id=atag.TagId WHERE atag.AssetId=a.Id AND tag.TenantId=a.TenantId AND tag.IsDeleted=0
             ORDER BY tag.Id FOR JSON PATH,INCLUDE_NULL_VALUES),'[]')) AS Tags,
           (SELECT COUNT(*) FROM dbo.AssetOrganizationUnits links
            WHERE links.TenantId=a.TenantId AND links.AssetId=a.Id AND links.IsDeleted=0) AS FoldersCount,
           CONVERT(varchar(23),a.LastModificationTime,126)+'Z' AS LastModificationTime,a.LastModifierUserId,
           CONVERT(varchar(23),a.CreationTime,126)+'Z' AS CreationTime,a.CreatorUserId,a.Id
    FROM dbo.AssetOrganizationUnits l
    JOIN dbo.Assets a ON a.Id=l.AssetId AND a.TenantId=l.TenantId
    OUTER APPLY (
        SELECT TOP (1) av.Value FROM dbo.AssetValues av
        WHERE a.ValueScope=0 AND a.Encrypted=0 AND a.ValueType IN (2,3,4) AND av.AssetId=a.Id
          AND av.IsDeleted=0 AND av.RobotId IS NULL AND av.ReleaseId IS NULL AND av.MachineId IS NULL AND av.UserId IS NULL
          AND av.CredentialStoreId IS NULL AND av.ExternalName IS NULL ORDER BY av.Id
    ) v
    WHERE a.IsDeleted=0 AND l.IsDeleted=0 AND l.TenantId=@P1 AND l.OrganizationUnitId=@P2
      AND (@P3 IS NULL OR a.Id=@P3)
    ORDER BY a.Id OFFSET @P4 ROWS FETCH NEXT @P5 ROWS ONLY
    FOR JSON PATH, INCLUDE_NULL_VALUES
) AS payload;
