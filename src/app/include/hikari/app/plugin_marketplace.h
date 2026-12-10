#pragma once

#include "hikari/app/plugin_manager.h"
#include "hikari/plugins/marketplace.h"

#include <QHash>
#include <QImage>
#include <QNetworkAccessManager>
#include <QObject>
#include <QPointer>
#include <QTimer>
#include <QUrl>
#include <QVariantList>
#include <QVariantMap>

#include <QSet>

#include <chrono>
#include <functional>
#include <map>
#include <optional>
#include <vector>

class QNetworkReply;
class QQmlEngine;

namespace hikari::ui {
class SettingsStore;
}

namespace hikari::app {

struct MarketplaceFeed {
    // Holds index.json and index.json.minisig, and index-i18n.json with its .minisig when there are translations;
    // packages, icons and screenshots must share its origin.
    // Empty: no marketplace.
    QUrl base;
    std::vector<minisign::PublicKey> keys;
    static MarketplaceFeed hikarisub();
};

class PluginMarketplace : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool available READ available CONSTANT)
    // "", "loading", "ready" or "failed".
    Q_PROPERTY(QString status READ status NOTIFY changed)
    Q_PROPERTY(QString problem READ problem NOTIFY changed)
    Q_PROPERTY(QVariantList listings READ listings NOTIFY changed)
    Q_PROPERTY(QStringList categories READ categories NOTIFY changed)
    Q_PROPERTY(QVariantMap offers READ offers NOTIFY changed)
    Q_PROPERTY(int updates READ updates NOTIFY changed)
    // The plugin id being downloaded; "" for none.
    Q_PROPERTY(QString downloading READ downloading NOTIFY downloadingChanged)

public:
    // `network` null: its own. `highestSerialFile` keeps the highest index serial accepted.
    PluginMarketplace(PluginManager &manager, ui::SettingsStore *settings, MarketplaceFeed feed, QString highestSerialFile,
                      QString version, QNetworkAccessManager *network = nullptr, QObject *parent = nullptr);
    ~PluginMarketplace() override;

    bool available() const { return !m_feed.base.isEmpty(); }
    QString status() const { return m_status; }
    QString problem() const { return m_problem; }
    // Rows {id, name, summary, description, authorName, official, version, unrestricted, categories, permissions: [text], license,
    // homepage, repo, published (yyyy-MM-dd), changelog, needs (the first HikariSub version with its API, or ""), icon,
    // screenshots: [{url, caption}], installedVersion, action ("install", "update", "installed" or "incompatible")},
    // icon and screenshot urls being image://marketplace/ sources for same-origin media only;
    // newest version first per plugin, by name. Revoked plugins and versions are left out.
    QVariantList listings() const { return m_listings; }
    QStringList categories() const { return m_categories; }
    // By installed id: {update: a newer listed version for a marketplace install, else "", move: true for a file
    // install the marketplace lists with the same author key}.
    QVariantMap offers() const { return m_offers; }
    // Updates waiting for consent, plus newer versions that won't install automatically.
    int updates() const { return m_updates; }
    QString downloading() const { return m_downloading; }

    // Fetches the whole index; never sends which plugins are installed.
    Q_INVOKABLE void refresh();
    // Refreshes now and every 24 hours while plugins.checkUpdates is on.
    void start();
    // Downloads the newest version `id` can run and reports the review through reviewed().
    Q_INVOKABLE void download(const QString &id);
    // Installs every newer listed version signed with the installed key, whatever plugins.autoUpdate says;
    // one that asks for more permissions is held for review instead, and a version already held is left to its Review….
    Q_INVOKABLE void updateAll();
    // Drops the update that waits for consent; automatic updates pass over its version.
    Q_INVOKABLE void keepCurrent(const QString &id);
    // An install link: fetches the index again, then download()s unless the newest version this
    // HikariSub runs is installed; a refusal comes through reviewed(). Only the last of several counts.
    Q_INVOKABLE void follow(const QString &id);
    // download() for the version the marketplace offers instead of a revoked one.
    Q_INVOKABLE void installLastGood(const QString &id);
    // Opens the listing's source repository; only https links open.
    Q_INVOKABLE bool openSource(const QString &id) const;
    // Updates wait while `busy` says the plugin is running a command or an event; pluginIdle() applies them.
    void setBusy(std::function<bool(const QString &)> busy) { m_busy = std::move(busy); }
    void pluginIdle(const QString &id);
    // Answers an image://marketplace/<id> source from listings(): a listed icon or screenshot, fetched once,
    // checked against the package media rules and fitted into `size` when it is valid. A null image when the id
    // isn't listed or the fetch or check fails.
    void image(const QString &id, QSize size, std::function<void(QImage)> done);

signals:
    void changed();
    void downloadingChanged();
    // PluginManager::reviewListed's answer; install with PluginManager::install.
    void reviewed(const QVariantMap &review);
    // The marketplace revoked the installed version, or the whole plugin when `lastGood` is "", so it was turned off.
    void revoked(const QString &id, const QString &name, const QString &version, const QString &reason,
                 const QString &lastGood);

private:
    QNetworkReply *get(const QUrl &url, qint64 limit);
    void indexFinished();
    void fetchTexts();
    void textsFinished();
    void fail(const QString &problem);
    void followLink();
    void rebuild();
    void schedule();
    bool sameOrigin(const QUrl &url) const;
    bool automaticUpdates() const;
    void offer(const QString &id, const QString &version, bool allowDowngrade);
    void revoke();
    void queueUpdates();
    void nextUpdate();
    QUrl mediaSource(const QUrl &url, bool icon);
    void mediaFinished(const QString &id);

    PluginManager &m_manager;
    ui::SettingsStore *m_settings;
    MarketplaceFeed m_feed;
    QString m_highestSerialFile;
    QString m_version;
    std::unique_ptr<QNetworkAccessManager> m_ownNetwork;
    QNetworkAccessManager *m_network;
    QTimer m_timer;
    QPointer<QNetworkReply> m_indexReply;
    QPointer<QNetworkReply> m_signatureReply;
    QPointer<QNetworkReply> m_textsReply;
    QPointer<QNetworkReply> m_textsSignatureReply;
    QPointer<QNetworkReply> m_packageReply;
    QPointer<QNetworkReply> m_updateReply;
    QString m_updating;
    std::function<bool(const QString &)> m_busy;
    QStringList m_queue;
    QString m_link;
    QSet<QString> m_triedThisIndex;
    std::map<QString, plugins::InstallReview> m_waiting;
    std::optional<plugins::MarketIndex> m_index;
    plugins::MarketTexts m_texts;
    std::int64_t m_textsSerialTried = 0;
    QString m_status;
    QString m_problem;
    QVariantList m_listings;
    QStringList m_categories;
    QVariantMap m_offers;
    int m_updates = 0;
    QString m_downloading;
    struct Media {
        QUrl url;
        bool icon = false;
    };
    QHash<QString, Media> m_media;
    QHash<QString, QByteArray> m_mediaBytes;
    qint64 m_mediaCached = 0;
    QHash<QString, QPointer<QNetworkReply>> m_mediaReplies;
    QHash<QString, std::vector<std::function<void(const QByteArray &)>>> m_mediaWaiting;
};

// Serves image://marketplace/ from `marketplace`, which must outlive the engine.
void attachMarketplaceImages(QQmlEngine &engine, PluginMarketplace &marketplace,
                             std::chrono::milliseconds drainTimeout = std::chrono::seconds(2));

}
