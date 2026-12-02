#pragma once

#include "hikari/backends/ai_mcp_server.h"

#include <QObject>
#include <QString>
#include <QVariantMap>

#include <functional>
#include <memory>

namespace hikari::ui {
class SettingsStore;
}

namespace hikari::app {

class AiFeatures;

/// HikariSub's MCP server: listening while AI is on and the user turned it on, on 127.0.0.1 too when they asked.
/// Where it listens goes in the endpoint file for `hikarisub --mcp`.
class AiMcp final : public QObject {
    Q_OBJECT
    /// Settings › AI's Copy setup: {claudeCode, codex, json, port}. json is empty while nothing listens on
    /// 127.0.0.1; port is the last HTTP port, 0 before the first.
    Q_PROPERTY(QVariantMap setup READ setup NOTIFY changed FINAL)
public:
    static constexpr const char *kSetting = "ai.mcp.server";
    static constexpr const char *kHttpSetting = "ai.mcp.http";
    static constexpr const char *kSkillsSetting = "ai.mcp.skills";

    enum class Start { Now, Held };

    /// An empty `endpointFile` keeps nothing, for tests without a user folder.
    /// `project` answers the active window's Project folder, empty without one.
    /// A Held server listens only after start().
    AiMcp(ui::SettingsStore &settings, AiFeatures &ai, QString endpointFile, std::function<QString()> project = {},
          Start start = Start::Now, QObject *parent = nullptr);
    ~AiMcp() override;

    void start();

    /// Null while off.
    backends::ai::McpServer *server() const { return m_server.get(); }
    /// The token survives restarts so agents' settings stay valid; the socket is empty while off.
    const backends::ai::McpEndpoint &endpoint() const { return m_endpoint; }

    /// What an agent starts for `--mcp`: the AppImage when HikariSub runs from one, else this executable.
    static QString program();
    QString claudeCodeSetup() const;
    QString codexSetup() const;
    QString httpSetup() const;
    QVariantMap setup() const;
    /// A new token, saved at once: connected agents are dropped, and HTTP agents need the JSON setup again.
    Q_INVOKABLE void resetToken();

signals:
    void changed();

private:
    void apply();
    void save();

    ui::SettingsStore &m_settings;
    AiFeatures &m_ai;
    QString m_endpointFile;
    std::function<QString()> m_project;
    backends::ai::McpEndpoint m_endpoint;
    std::unique_ptr<backends::ai::McpServer> m_server;
    int m_busySource = 0;
    bool m_held = false;
};

}
