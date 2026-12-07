-- Tiberius binds account, tenant, CloudEvent id, topic, UTC time, normalized model, original data.
SET NOCOUNT ON;
SET XACT_ABORT ON;
BEGIN TRY
    BEGIN TRANSACTION;
    DECLARE @account uniqueidentifier=@P1, @tenant uniqueidentifier=@P2;
    DECLARE @event nvarchar(256)=@P3, @topic nvarchar(256)=@P4, @time datetime2=@P5;
    DECLARE @model nvarchar(max)=@P6, @raw nvarchar(max)=@P7;
    IF EXISTS (SELECT 1 FROM resx.Ledger WITH (UPDLOCK,HOLDLOCK)
      WHERE TenantKey=@tenant AND EntityId=@event AND EventName=@topic)
    BEGIN
        COMMIT TRANSACTION;
        RETURN;
    END;
    DECLARE @entityKey uniqueidentifier=TRY_CONVERT(uniqueidentifier,JSON_VALUE(@model,'$.entityKey'));
    DECLARE @folderKey uniqueidentifier=COALESCE(TRY_CONVERT(uniqueidentifier,JSON_VALUE(@model,'$.folderKey')),
                                                 TRY_CONVERT(uniqueidentifier,JSON_VALUE(@model,'$.key')));
    DECLARE @entity bigint,@folder bigint,@scope int,@search int,@folderType int;
    SELECT @entity=Id FROM resx.Entities WITH (UPDLOCK,HOLDLOCK)
      WHERE EntityKey=@entityKey AND AccountKey=@account AND TenantKey=@tenant;
    SELECT @folder=Id FROM resx.Folders WITH (UPDLOCK,HOLDLOCK)
      WHERE [Key]=@folderKey AND AccountKey=@account AND TenantKey=@tenant;
    IF @topic=N'folders.update' OR (@topic=N'folders.create' AND @folder IS NULL)
    BEGIN
        SET @folderType=CASE JSON_VALUE(@model,'$.type') WHEN N'Personal' THEN 1 WHEN N'Virtual' THEN 2 WHEN N'Solution' THEN 3 ELSE 0 END;
        IF @folder IS NULL
            INSERT resx.Folders([Key],DisplayName,Code,[Timestamp],UserKey,AccountKey,TenantKey,FullyQualifiedName,[Type])
              VALUES(@folderKey,JSON_VALUE(@model,'$.displayName'),JSON_VALUE(@model,'$.code'),@time,NULL,@account,@tenant,JSON_VALUE(@model,'$.fullyQualifiedName'),@folderType);
        ELSE
            UPDATE resx.Folders SET DisplayName=JSON_VALUE(@model,'$.displayName'),Code=JSON_VALUE(@model,'$.code'),
                FullyQualifiedName=JSON_VALUE(@model,'$.fullyQualifiedName'),[Type]=@folderType
              WHERE Id=@folder;
    END;
    IF @topic=N'folders.delete'
    BEGIN
        DELETE FROM resx.EntityFolders WHERE FolderId=@folder AND AccountKey=@account AND TenantKey=@tenant;
        DELETE FROM resx.Folders WHERE Id=@folder;
    END;
    DECLARE @writeEntity bit=CASE WHEN @topic=N'entities.update' OR (@topic=N'entities.create' AND @entity IS NULL) THEN 1 ELSE 0 END;
    DECLARE @insertEntity bit=CASE WHEN @writeEntity=1 AND @entity IS NULL THEN 1 ELSE 0 END;
    IF @writeEntity=1
    BEGIN
        IF @insertEntity=1 AND @folderKey IS NOT NULL AND @folder IS NULL THROW 51000,'Missing folder',1;
        SET @scope=CASE JSON_VALUE(@model,'$.scope') WHEN N'Folder' THEN 2 WHEN N'Tenant' THEN 1 ELSE 0 END;
        SET @search=CASE JSON_VALUE(@model,'$.searchState') WHEN N'Hidden' THEN 1 ELSE 0 END;
        DECLARE @description nvarchar(max);
        SELECT @description=description FROM OPENJSON(@model) WITH (description nvarchar(max) '$.description');
        IF @entity IS NULL
        BEGIN
            INSERT resx.Entities(EntityKey,EntityType,AccountKey,TenantKey,UserKey,DisplayName,[Description],[Timestamp],[Source],[Scope],SearchState)
              VALUES(@entityKey,JSON_VALUE(@model,'$.entityType'),@account,@tenant,NULL,JSON_VALUE(@model,'$.name'),@description,@time,
                     COALESCE(JSON_VALUE(@model,'$.source'),N''),@scope,@search);
            SET @entity=SCOPE_IDENTITY();
        END
        ELSE
            UPDATE resx.Entities SET DisplayName=JSON_VALUE(@model,'$.name'),[Description]=@description WHERE Id=@entity;
        IF JSON_QUERY(@model,'$.tags') IS NOT NULL
        BEGIN
            -- EntityModel.Tags=null preserves the old links. An explicit empty array removes them.
            DECLARE @tags TABLE(ordinal int PRIMARY KEY, displayName nvarchar(256), displayValue nvarchar(256),
                normalizedName nvarchar(256), normalizedValue nvarchar(256), kind int);
            ;WITH submitted AS (
                SELECT CONVERT(int,j.[key]) ordinal,t.*,
                    ROW_NUMBER() OVER(PARTITION BY t.normalizedName,t.normalizedValue ORDER BY CONVERT(int,j.[key])) n
                FROM OPENJSON(@model,'$.tags') j CROSS APPLY OPENJSON(j.value) WITH (
                    displayName nvarchar(256),displayValue nvarchar(256),normalizedName nvarchar(256),normalizedValue nvarchar(256),kind int) t
            )
            INSERT @tags SELECT ordinal,displayName,displayValue,normalizedName,normalizedValue,kind FROM submitted WHERE n=1;

            ;WITH labels AS (
                SELECT *, ROW_NUMBER() OVER(PARTITION BY normalizedName,kind ORDER BY ordinal) n FROM @tags
            )
            INSERT resx.TagLabels([Key],DisplayName,NormalizedName,[Type],[Timestamp],AccountKey,TenantKey,DataType)
                SELECT NEWID(),l.displayName,l.normalizedName,l.kind,SYSUTCDATETIME(),@account,@tenant,0
                FROM labels l WHERE n=1 AND NOT EXISTS(
                    SELECT 1 FROM resx.TagLabels old WITH(UPDLOCK,HOLDLOCK) WHERE old.AccountKey=@account AND old.TenantKey=@tenant
                    AND old.NormalizedName=l.normalizedName AND old.[Type]=l.kind);
            INSERT resx.TagValues([Key],DisplayValue,NormalizedValue,[Timestamp],AccountKey,TenantKey,TagLabelId)
                SELECT NEWID(),t.displayValue,t.normalizedValue,SYSUTCDATETIME(),@account,@tenant,label.Id FROM @tags t
                CROSS APPLY(SELECT TOP (1) l.Id FROM resx.TagLabels l WHERE l.AccountKey=@account AND l.TenantKey=@tenant
                    AND l.NormalizedName=t.normalizedName AND l.[Type]=1 ORDER BY l.Id) label
                WHERE t.kind=1 AND NOT EXISTS(
                    SELECT 1 FROM resx.TagValues v WITH(UPDLOCK,HOLDLOCK) WHERE v.TagLabelId=label.Id AND v.AccountKey=@account
                    AND v.TenantKey=@tenant AND v.NormalizedValue=t.normalizedValue);
            INSERT resx.Tags([Key],DisplayName,NormalizedName,DisplayValue,NormalizedValue,[Type],[Timestamp],AccountKey,TenantKey)
                SELECT NEWID(),t.displayName,t.normalizedName,t.displayValue,t.normalizedValue,t.kind,SYSUTCDATETIME(),@account,@tenant
                FROM @tags t WHERE NOT EXISTS(
                    SELECT 1 FROM resx.Tags old WITH(UPDLOCK,HOLDLOCK) WHERE old.AccountKey=@account AND old.TenantKey=@tenant
                    AND old.NormalizedName=t.normalizedName AND old.NormalizedValue=t.normalizedValue);
            DECLARE @tagIds TABLE(Id bigint PRIMARY KEY);
            INSERT @tagIds SELECT stored.Id FROM @tags t JOIN resx.Tags stored
                ON stored.AccountKey=@account AND stored.TenantKey=@tenant AND stored.NormalizedName=t.normalizedName
                AND stored.NormalizedValue=t.normalizedValue;
            DELETE et FROM resx.EntityTags et WHERE et.EntityId=@entity AND et.AccountKey=@account AND et.TenantKey=@tenant
                AND NOT EXISTS(SELECT 1 FROM @tagIds posted WHERE posted.Id=et.TagId);
            INSERT resx.EntityTags(EntityId,TagId,AccountKey,TenantKey)
                SELECT @entity,t.Id,@account,@tenant FROM @tagIds t WHERE NOT EXISTS(
                    SELECT 1 FROM resx.EntityTags et WITH(UPDLOCK,HOLDLOCK) WHERE et.EntityId=@entity AND et.TagId=t.Id);
        END;
        DELETE FROM resx.EntityDependencies WHERE EntityId=@entity AND AccountKey=@account AND TenantKey=@tenant;
        INSERT resx.EntityDependencies(EntityId,DependsOnId,AccountKey,TenantKey)
          SELECT DISTINCT @entity,e.Id,@account,@tenant FROM OPENJSON(@model,'$.dependencies') dep
          JOIN resx.Entities e ON e.EntityKey=TRY_CONVERT(uniqueidentifier,dep.value)
          WHERE e.AccountKey=@account AND e.TenantKey=@tenant;
    END;
    IF @topic=N'entities.link' AND (@entity IS NULL OR @folder IS NULL)
        THROW 51000,'Missing folder or entity',1;
    IF (@insertEntity=1 OR @topic=N'entities.link') AND @folder IS NOT NULL
        AND NOT EXISTS(SELECT 1 FROM resx.EntityFolders WITH(UPDLOCK,HOLDLOCK) WHERE EntityId=@entity AND FolderId=@folder)
        INSERT resx.EntityFolders(EntityId,FolderId,EntityKey,FolderKey,AccountKey,TenantKey)
          VALUES(@entity,@folder,@entityKey,@folderKey,@account,@tenant);
    IF @topic=N'entities.unlink'
        DELETE FROM resx.EntityFolders WHERE EntityId=@entity AND FolderId=@folder AND AccountKey=@account AND TenantKey=@tenant;
    IF @topic=N'entities.delete'
    BEGIN
        DELETE FROM resx.EntityFolders WHERE EntityId=@entity AND AccountKey=@account AND TenantKey=@tenant;
        DELETE FROM resx.EntityDependencies WHERE EntityId=@entity AND AccountKey=@account AND TenantKey=@tenant;
        DELETE FROM resx.Entities WHERE Id=@entity;
    END;
    INSERT resx.Ledger(EntityId,EntityName,EventName,CustomData,[State],CreationTime,TenantKey)
      VALUES(@event,@topic,@topic,@raw,1,@time,@tenant);
    COMMIT TRANSACTION;
END TRY
BEGIN CATCH
    IF XACT_STATE()<>0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
