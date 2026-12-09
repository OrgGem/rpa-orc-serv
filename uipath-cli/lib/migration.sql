-- @delta and @databaseName are supplied by the caller.
SET NOCOUNT ON;
SET XACT_ABORT ON;
SET LOCK_TIMEOUT 15000;
IF @@TRANCOUNT <> 0 THROW 51000, 'Use a connection without an active transaction.', 1;
IF DB_NAME() <> @databaseName THROW 51001, 'Select the correct UiPath database.', 1;
DECLARE @d TABLE (
    kind varchar(6) NOT NULL, id int NOT NULL, client int NOT NULL,
    previous nvarchar(max) NOT NULL, target nvarchar(max) NOT NULL,
    PRIMARY KEY (kind, id)
);
INSERT @d SELECT kind, id, client, previous, target FROM OPENJSON(@delta)
WITH (kind varchar(6), id int, client int, previous nvarchar(max), target nvarchar(max));
IF NOT EXISTS (SELECT 1 FROM @d) OR EXISTS (SELECT 1 FROM @d WHERE kind NOT IN ('login','logout'))
    THROW 51002, 'Invalid callback migration plan.', 1;
DECLARE @login int = (SELECT COUNT(*) FROM @d WHERE kind='login');
DECLARE @logout int = (SELECT COUNT(*) FROM @d WHERE kind='logout');
BEGIN TRY
    BEGIN TRANSACTION;
    IF EXISTS (SELECT 1 FROM [identity].[ClientRedirectUris] u WITH (UPDLOCK,HOLDLOCK)
        JOIN @d d ON d.kind='login' AND d.client=u.ClientId AND u.RedirectUri=d.target AND u.Id<>d.id)
       OR EXISTS (SELECT 1 FROM [identity].[ClientPostLogoutRedirectUris] u WITH (UPDLOCK,HOLDLOCK)
        JOIN @d d ON d.kind='logout' AND d.client=u.ClientId AND u.PostLogoutRedirectUri=d.target AND u.Id<>d.id)
        THROW 51003, 'A target callback already exists for this client.', 1;

    UPDATE u SET RedirectUri=d.target
        FROM [identity].[ClientRedirectUris] u
        JOIN @d d ON d.kind='login' AND d.id=u.Id AND d.client=u.ClientId
        WHERE u.RedirectUri COLLATE Latin1_General_100_BIN2=d.previous
          AND DATALENGTH(u.RedirectUri)=DATALENGTH(d.previous);
    IF @@ROWCOUNT <> @login THROW 51004, 'Login registrations changed. Rolling back.', 1;

    UPDATE u SET PostLogoutRedirectUri=d.target
        FROM [identity].[ClientPostLogoutRedirectUris] u
        JOIN @d d ON d.kind='logout' AND d.id=u.Id AND d.client=u.ClientId
        WHERE u.PostLogoutRedirectUri COLLATE Latin1_General_100_BIN2=d.previous
          AND DATALENGTH(u.PostLogoutRedirectUri)=DATALENGTH(d.previous);
    IF @@ROWCOUNT <> @logout THROW 51005, 'Logout registrations changed. Rolling back.', 1;

    IF (SELECT COUNT(*) FROM [identity].[ClientRedirectUris] u
        JOIN @d d ON d.kind='login' AND d.id=u.Id AND d.client=u.ClientId
        WHERE u.RedirectUri COLLATE Latin1_General_100_BIN2=d.target AND DATALENGTH(u.RedirectUri)=DATALENGTH(d.target)) <> @login
       OR (SELECT COUNT(*) FROM [identity].[ClientPostLogoutRedirectUris] u
        JOIN @d d ON d.kind='logout' AND d.id=u.Id AND d.client=u.ClientId
        WHERE u.PostLogoutRedirectUri COLLATE Latin1_General_100_BIN2=d.target AND DATALENGTH(u.PostLogoutRedirectUri)=DATALENGTH(d.target)) <> @logout
        THROW 51006, 'Callback verification failed. Rolling back.', 1;
    COMMIT TRANSACTION;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
