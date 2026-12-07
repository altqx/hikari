#pragma once

#include <QHash>
#include <QJSValue>
#include <QObject>
#include <QPointer>
#include <QQuickWindow>
#include <QRect>
#include <QSize>
#include <QtQml/qqmlregistration.h>

#include <functional>
#include <optional>

class QQmlEngine;
class QQuickItem;
class QWindow;

namespace hikari::ui {

// KDDW is process-wide and serves one QML engine: false while an earlier engine still lives.
bool attachDocking(QQmlEngine &engine);

// Not on Wayland, where the compositor places windows.
int keepFloatingPanelsOnScreen();
// Hides the visible floating panels of `main` and returns them.
QList<QWindow *> hideFloatingPanelsOf(const QWindow *main);

// `frame` as it is when the strip at its top reaches one of `screens`; otherwise moved whole onto
// `fallback`, shrunk to fit it.
QRect fitOnScreens(const QRect &frame, int strip, const QList<QRect> &screens, const QRect &fallback);
// `frame` when one of `screens` holds it whole; otherwise moved whole onto the screen it overlaps most, or onto
// `fallback` when it overlaps none, shrunk to fit.
QRect wholeOnScreens(const QRect &frame, const QList<QRect> &screens, const QRect &fallback);
// `frame` moved whole onto the screen holding `point`, shrunk to fit; as wholeOnScreens when no screen holds it.
QRect wholeOnScreenAt(const QRect &frame, QPoint point, const QList<QRect> &screens, const QRect &fallback);
// `frame` when at least half of it is on `screens`; otherwise as wholeOnScreens.
QRect mostlyOnScreens(const QRect &frame, const QList<QRect> &screens, const QRect &fallback);
// The client rectangle of a top-level `window` placed at `client`, by the rules above, on the available
// geometry of the screens there are.
QRect clientWholeOnScreens(const QWindow &window, const QRect &client);
QRect clientMostlyOnScreens(const QWindow &window, const QRect &client);
QRect clientWholeOnScreenAt(const QWindow &window, const QRect &client, QPoint point);

// The groups a panel placed at `place` may join as a tab, nearest first: those sharing an edge with `place`, the
// longest edge first, then the rest, the largest first; ties keep their order.
QList<int> groupsByNearness(const QRect &place, const QList<QRect> &groups);

int fitFloatingLayouts();

void refreshDockConstraints();

// KDDW re-docks a panel at its live minimum, and a floating panel's can be larger than its docked one.
// While alive, floating panels have the minimum they last had docked.
class DockedMinimums {
public:
    DockedMinimums();
    ~DockedMinimums();
    DockedMinimums(const DockedMinimums &) = delete;
    DockedMinimums &operator=(const DockedMinimums &) = delete;

private:
    QHash<QString, QSize> m_floating;
};

// While locked KDDW starts no panel drag and the header's float gestures do nothing.
void setLayoutLocked(bool locked);
bool layoutLocked();

namespace dockchrome {
inline constexpr int kHeaderHeight = 30;
inline constexpr int kTabGap = 12;
inline constexpr int kResizeGrip = 4;
QRect resizedFrom(const QRect &from, Qt::Edges edges, QPoint delta, QSize minimum);
// false refuses every window system resize, so the engine resizes.
void overrideSystemResize(std::optional<bool> allowed);
// 0 on X11 without a compositing manager, where the transparent margin would come out black.
int floatingShadow();
bool windowSystemComposites();
void overrideCompositing(std::optional<bool> composites);

inline constexpr int kScaleSettleMs = 250;
inline constexpr int kScreenLossWatchMs = 2000;
// Windows' scale (GetDpiForWindow / 96) can change before Qt's devicePixelRatio does; nullopt elsewhere.
std::optional<qreal> nativeScale(QWindow *window);
void overrideNativeScale(std::function<std::optional<qreal>(QWindow *)> scale);
}

class Docking : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON
    Q_PROPERTY(int floatingShadow READ floatingShadow CONSTANT FINAL)
    Q_PROPERTY(int resizeGrip READ resizeGrip CONSTANT FINAL)
    Q_PROPERTY(int headerRevision READ headerRevision NOTIFY headersChanged FINAL)
    Q_PROPERTY(QString openMenu READ openMenu WRITE setOpenMenu NOTIFY openMenuChanged FINAL)
    Q_PROPERTY(int windowTitleRevision READ windowTitleRevision NOTIFY windowSystemTitlesChanged FINAL)
    Q_PROPERTY(bool layoutLocked READ isLayoutLocked NOTIFY layoutLockedChanged FINAL)
public:
    explicit Docking(QObject *parent = nullptr);
    ~Docking() override;

    static int floatingShadow() { return dockchrome::floatingShadow(); }
    static int resizeGrip() { return dockchrome::kResizeGrip; }
    int headerRevision() const { return m_revision; }
    QString openMenu() const { return m_openMenu; }
    void setOpenMenu(const QString &uniqueName);
    int windowTitleRevision() const { return m_windowTitleRevision; }
    static bool isLayoutLocked() { return layoutLocked(); }

    // A Wayland compositor may frame a floating panel's window although it asked for no frame.
    Q_INVOKABLE bool windowSystemTitle(QWindow *window) const;
    Q_INVOKABLE bool windowSystemFrame(QWindow *window) const;
    Q_INVOKABLE int windowShadow(QWindow *window) const;

    Q_INVOKABLE QString dockNameAt(QObject *tabBar, int index) const;
    // On Wayland KDDW drags panels with real drag-and-drop into a QML DropArea whose dropAreaCpp names this view.
    Q_INVOKABLE QObject *mainDropArea(const QString &uniqueName) const;
    Q_INVOKABLE bool resizeInLayout(const QString &uniqueName, int left, int top, int right, int bottom);
    Q_INVOKABLE bool setMinimumSize(const QString &uniqueName, QSize size);
    Q_INVOKABLE QSize minimumSize(const QString &uniqueName) const;
    /// Builds a closed panel's body now, so anything reading the panel finds it; an open panel's body is already built.
    Q_INVOKABLE QQuickItem *ensureBody(const QString &uniqueName) const;
    Q_INVOKABLE bool followLayoutMinimum(const QString &mainName);
    /// Width beside the main's view that the window minimum leaves out, because it can shrink (the side bars past their minimum).
    Q_INVOKABLE bool setShrinkableWidth(const QString &mainName, int width);
    Q_INVOKABLE QSize layoutMinimumSize(const QString &mainName) const;
    /// For a panel just docked for the first time: when its docking area's layout minimum no longer fits the
    /// area, the panel becomes a tab of the first group in groupsByNearness(). True when it moved.
    Q_INVOKABLE bool fitFirstPlacement(const QString &uniqueName);
    Q_INVOKABLE int screenAvailableWidth(QQuickItem *item) const;

    // MUST KILL: `horizontal` means "keeps a one-tab bar even when alone", not an orientation
    Q_INVOKABLE void setPanelHeader(const QString &uniqueName, bool horizontal, QQuickItem *toolbar);
    Q_INVOKABLE bool isHorizontal(const QString &uniqueName) const;
    // The header's tooltip for a panel; "" shows none.
    Q_INVOKABLE void setPanelTip(const QString &uniqueName, const QString &tip);
    Q_INVOKABLE QString panelTip(const QString &uniqueName) const;
    Q_INVOKABLE bool hasPlace(const QString &uniqueName) const;
    Q_INVOKABLE QQuickItem *toolbar(const QString &uniqueName) const;
    /// While the panel's toolbar is out of view: its buttons in order, each as {button, choice}; `choice` marks a
    /// segment of a SegmentedButtons. Empty while the toolbar shows.
    Q_INVOKABLE QVariantList hiddenToolbarButtons(const QString &uniqueName) const;
    Q_INVOKABLE void requestMenu(const QString &uniqueName, QQuickItem *anchor);
    Q_INVOKABLE QStringList titleBarPanels(QObject *titleBarView) const;
    /// False when nothing handles closeRequested, so the caller closes the panels itself.
    Q_INVOKABLE bool requestClose(const QStringList &uniqueNames);
    Q_INVOKABLE bool toggleFloating(const QString &uniqueName);
    Q_INVOKABLE QRect placeInLayout(const QString &uniqueName) const;
    Q_INVOKABLE QString dockRightOf(const QString &uniqueName) const;
    Q_INVOKABLE int tabIndex(const QString &uniqueName) const;
    Q_INVOKABLE int tabCount(const QString &uniqueName) const;
    Q_INVOKABLE bool moveTab(const QString &uniqueName, int step);
    Q_INVOKABLE bool startSystemMove(QQuickItem *from);
    // The window system's resize, else the engine's until the button is released.
    Q_INVOKABLE void startResize(QWindow *window, int edges, QPointF globalPressPosition);
    // KDDW's main window closes every panel on QEvent::Close before the window's own handler runs.
    Q_INVOKABLE void guardClose(QQuickWindow *window, const QJSValue &admit);
    Q_INVOKABLE void requestKeyboardContextMenu();

signals:
    void headersChanged();
    void systemMoveRequested(QWindow *window);
    void menuRequested(const QString &uniqueName, QQuickItem *anchor);
    void closeRequested(const QStringList &uniqueNames);
    void openMenuChanged();
    void windowSystemTitlesChanged();
    void layoutLockedChanged();
    void layoutChangeRefused();
    // A followed main window's layoutMinimumSize() changed.
    void layoutMinimumChanged();

private:
    struct Header {
        bool horizontal = false;
        QPointer<QQuickItem> toolbar;
    };
    QHash<QString, Header> m_headers;
    QHash<QString, QString> m_tips;
    int m_revision = 0;
    QString m_openMenu;
    int m_windowTitleRevision = 0;
};

}
