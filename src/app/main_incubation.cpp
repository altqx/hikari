#include "hikari/app/main_incubation.h"

#include <QDebug>
#include <QElapsedTimer>
#include <QLoggingCategory>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQmlIncubationController>
#include <QQmlIncubator>
#include <QQuickWindow>
#include <QTimer>
#include <QUrl>

namespace hikari::app {

namespace {

constexpr int kSliceMs = 8;

Q_LOGGING_CATEGORY(incubationLog, "hikari.incubation")

}

int drainIncubation(QQmlEngine &engine, std::chrono::milliseconds cap)
{
    QQmlIncubationController *controller = engine.incubationController();
    if (!controller)
        return 0;
    const int pending = controller->incubatingObjectCount();
    QElapsedTimer spent;
    spent.start();
    while (controller->incubatingObjectCount() > 0 && spent.elapsed() < cap.count())
        controller->incubateFor(kSliceMs);
    const int left = controller->incubatingObjectCount();
    qCDebug(incubationLog) << "drained" << pending - left << "of" << pending << "objects in" << spent.elapsed() << "ms";
    if (left > 0)
        qWarning() << "Still incubating" << left << "objects as the engine goes";
    return left;
}

class MainIncubation::Controller : public QObject, public QQmlIncubationController {
public:
    Controller()
    {
        m_timer.setInterval(0);
        QObject::connect(&m_timer, &QTimer::timeout, this, [this] { incubateFor(kSliceMs); });
    }

protected:
    void incubatingObjectCountChanged(int count) override
    {
        if (count > 0)
            m_timer.start();
        else
            m_timer.stop();
    }

private:
    QTimer m_timer;
};

class MainIncubation::Incubator : public QQmlIncubator {
public:
    explicit Incubator(MainIncubation &owner)
        : QQmlIncubator(Asynchronous)
        , m_owner(owner)
    {
    }

protected:
    void setInitialState(QObject *object) override
    {
        if (auto *window = qobject_cast<QQuickWindow *>(object); window && m_owner.m_hooks.created)
            m_owner.m_hooks.created(*window);
    }
    void statusChanged(Status status) override
    {
        if (status == Ready)
            QMetaObject::invokeMethod(&m_owner, &MainIncubation::finish, Qt::QueuedConnection);
        else if (status == Error)
            QMetaObject::invokeMethod(&m_owner, [this] { m_owner.fail(errors()); }, Qt::QueuedConnection);
    }

private:
    MainIncubation &m_owner;
};

MainIncubation::MainIncubation(QQmlEngine &engine, QVariantMap properties, Hooks hooks)
    : m_engine(engine)
    , m_engineAlive(&engine)
    , m_properties(std::move(properties))
    , m_hooks(std::move(hooks))
    , m_controller(std::make_unique<Controller>())
{
    m_properties.insert(QStringLiteral("visible"), false);
    m_properties.insert(QStringLiteral("building"), true);
}

MainIncubation::~MainIncubation()
{
    if (!m_engineAlive) {
        // QQmlIncubator and QQmlComponent reach into their engine when destroyed.
        static_cast<void>(m_incubator.release());
        static_cast<void>(m_component.release());
        return;
    }
    if (m_engine.incubationController() == m_controller.get())
        m_engine.setIncubationController(m_previousController);
}

void MainIncubation::start()
{
    m_previousController = m_engine.incubationController();
    m_engine.setIncubationController(m_controller.get());
    m_component = std::make_unique<QQmlComponent>(&m_engine);
    connect(m_component.get(), &QQmlComponent::statusChanged, this, [this](QQmlComponent::Status status) {
        if (status == QQmlComponent::Ready)
            create();
        else if (status == QQmlComponent::Error)
            fail(m_component->errors());
    });
    // loadFromModule(…, Asynchronous) crashes in incubateCppBasedComponent on Qt 6.12; the URL is the same unit.
    m_component->loadUrl(QUrl(QStringLiteral("qrc:/qt/qml/Hikari/Ui/Main.qml")), QQmlComponent::Asynchronous);
    if (m_component->isReady())
        create();
    else if (m_component->isError())
        fail(m_component->errors());
}

void MainIncubation::create()
{
    if (m_incubator)
        return;
    m_incubator = std::make_unique<Incubator>(*this);
    m_incubator->setInitialProperties(m_properties);
    m_component->create(*m_incubator);
}

void MainIncubation::finish()
{
    QObject *object = m_incubator->object();
    auto *window = qobject_cast<QQuickWindow *>(object);
    if (!window) {
        delete object;
        fail({});
        return;
    }
    m_window.reset(window);
    m_engine.setIncubationController(m_previousController ? m_previousController : window->incubationController());
    if (m_hooks.complete)
        m_hooks.complete(*window);
    window->setProperty("building", false);
    window->setVisible(true);
    if (m_hooks.shown)
        m_hooks.shown(*window);
}

void MainIncubation::fail(const QList<QQmlError> &errors)
{
    if (m_engine.incubationController() == m_controller.get())
        m_engine.setIncubationController(m_previousController);
    for (const QQmlError &error : errors)
        qWarning().noquote() << error.toString();
    if (m_hooks.failed)
        m_hooks.failed(errors);
}

}
