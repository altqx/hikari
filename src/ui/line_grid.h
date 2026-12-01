#pragma once

#include "hikari/core/document.h"
#include "theme.h"

#include <QAbstractItemModel>
#include <QColor>
#include <QVariantList>
#include <QVariantMap>
#include <QPointer>
#include <QQuickPaintedItem>
#include <QtQml/qqmlregistration.h>

#include <map>
#include <optional>
#include <vector>

namespace hikari::ui {

struct GridGeometry {
    double rowHeight = 20;
    double headerHeight = 0;

    int firstVisibleRow(double contentY) const;
    int visibleRowCount(double contentY, double viewportHeight, int rowCount) const;
    int rowAt(double viewportY, double contentY, int rowCount) const;
    double contentHeight(int rowCount) const { return headerHeight + rowCount * rowHeight; }
};

// MUST KILL: state is a raw ComparisonRole int (0 none, 1 match, 2 differs) and colours a list indexed by magic slots
std::optional<QColor> comparisonBackground(int state, bool comment, bool selected, const QVariantList &colours,
                                           const QColor &selection);
QColor selectionOver(const QColor &colour, const QColor &selection);
QColor onFrameTint(const theme::Roles &roles, const QColor &row);
QColor commentInk(const theme::Roles &roles, const QColor &background);

enum class RunFold { None, Folded, Unfolded };

class LineGrid : public QQuickPaintedItem {
    Q_OBJECT
    QML_NAMED_ELEMENT(HikariGrid)
    Q_PROPERTY(QAbstractItemModel *model READ model WRITE setModel NOTIFY modelChanged)
    Q_PROPERTY(qreal contentY READ contentY WRITE setContentY NOTIFY contentYChanged)
    Q_PROPERTY(qreal contentHeight READ contentHeight NOTIFY contentHeightChanged)
    Q_PROPERTY(qreal contentX READ contentX WRITE setContentX NOTIFY contentXChanged)
    Q_PROPERTY(qreal contentWidth READ contentWidth NOTIFY viewportChanged)
    Q_PROPERTY(qreal viewportWidth READ viewportWidth NOTIFY viewportChanged)
    Q_PROPERTY(qreal viewportHeight READ viewportHeight NOTIFY viewportChanged)
    Q_PROPERTY(bool verticalScrollBarShown READ verticalScrollBarShown NOTIFY viewportChanged)
    Q_PROPERTY(bool horizontalScrollBarShown READ horizontalScrollBarShown NOTIFY viewportChanged)
    Q_PROPERTY(qreal scrollBarRoom READ scrollBarRoom CONSTANT)
    Q_PROPERTY(QVariantMap columnWidths READ columnWidths WRITE setColumnWidths NOTIFY columnWidthsChanged)
    Q_PROPERTY(qreal rowHeight READ rowHeight NOTIFY rowHeightChanged)
    Q_PROPERTY(qreal headerHeight READ headerHeight NOTIFY rowHeightChanged)
    Q_PROPERTY(int lastPaintedRowCount READ lastPaintedRowCount NOTIFY painted)
    Q_PROPERTY(QString accessibleName MEMBER m_accessibleName NOTIFY accessibleNameChanged)
    // A column title's explanation over the header, or a Line's QC notes over its number.
    Q_PROPERTY(QString hoverToolTip READ hoverToolTip NOTIFY hoverToolTipChanged)
    Q_PROPERTY(QRectF hoverToolTipCell READ hoverToolTipCell NOTIFY hoverToolTipChanged)
    // Each shown row on the current video frame, as (row + 0.5) / rows.
    Q_PROPERTY(QList<qreal> onFrameTicks READ onFrameTicks NOTIFY onFrameTicksChanged)
    Q_PROPERTY(bool mutedNumberAndTimes READ mutedNumberAndTimes WRITE setMutedNumberAndTimes NOTIFY mutedNumberAndTimesChanged)

public:
    explicit LineGrid(QQuickItem *parent = nullptr);

    QAbstractItemModel *model() const { return m_model; }
    void setModel(QAbstractItemModel *model);
    qreal contentY() const { return m_contentY; }
    void setContentY(qreal y);
    qreal contentHeight() const;
    qreal contentX() const { return m_contentX; }
    void setContentX(qreal x);
    qreal contentWidth() const { return m_contentWidth; }
    qreal viewportWidth() const { return m_viewport.width(); }
    qreal viewportHeight() const { return m_viewport.height(); }
    bool verticalScrollBarShown() const { return m_verticalBar; }
    bool horizontalScrollBarShown() const { return m_horizontalBar; }
    static constexpr qreal scrollBarRoom() { return 10; }
    QVariantMap columnWidths() const;
    void setColumnWidths(const QVariantMap &widths);
    qreal rowHeight() const { return m_geometry.rowHeight; }
    qreal headerHeight() const { return m_geometry.headerHeight; }
    const GridGeometry &geometry() const { return m_geometry; }

    Q_INVOKABLE int rowAt(qreal y) const;
    Q_INVOKABLE void makeLineVisible(qulonglong id);
    Q_INVOKABLE void requestMenu();
    Q_INVOKABLE bool foldsWith(int key, int modifiers) const;
    Q_INVOKABLE void scrollToTopRow(int row) { setContentY(row * m_geometry.rowHeight); }

    std::optional<core::LineId> lineAtRow(int row) const;
    int rowOfLine(core::LineId id) const;
    std::optional<core::LineId> activeLine() const;
    int currentRow() const;
    int currentColumn() const { return m_currentColumn; }
    bool isRowSelected(int row) const;
    QList<int> shownSelectedRows() const;
    int selectedCount() const;
    int hiddenSelectedCount() const;
    QString cellText(int row, int column) const;
    // MUST KILL: reads LineStateRole as magic bits (&3: 1 changed, 2 saved; 4 unconfirmed; 8 bookmarked)
    QString rowStateText(int row) const;
    QString columnTitle(int column) const;
    RunFold runFold(int row) const;
    int textColumn() const;
    int columnCount() const;
    QRectF cellRect(int row, int column) const;
    int dividerAt(QPointF at) const;
    void resizeColumn(int column, double width);
    void fitColumn(int column);
    void scrollToRow(int row);
    void scrollToColumn(int column);
    int lastPaintedRowCount() const { return m_lastPainted; }

    void paint(QPainter *painter) override;

    double markWidth() const { return m_markWidth; }
    QString accessibleName() const { return m_accessibleName; }
    QString hoverToolTip() const { return m_hoverToolTip; }
    QRectF hoverToolTipCell() const { return m_hoverToolTipCell; }
    QList<qreal> onFrameTicks() const { return m_onFrameTicks; }
    bool mutedNumberAndTimes() const { return m_mutedNumberAndTimes; }
    void setMutedNumberAndTimes(bool on)
    {
        if (on == m_mutedNumberAndTimes)
            return;
        m_mutedNumberAndTimes = on;
        emit mutedNumberAndTimesChanged();
        update();
    }
    int columnAt(qreal x) const;

signals:
    void hiddenBlockToggleRequested(int documentRow);
    void activeLineFallbackRequested(qulonglong id);
    void groupToggleRequested(qulonglong description);
    void foldToggleRequested(qulonglong first);
    void groupMenuRequested(qulonglong description, qreal x, qreal y);
    void activeLineRequested(qulonglong lineId);
    void extendRequested(int rows);
    void lineClicked(qulonglong lineId, int modifiers, bool endColumn, bool doubleClick);
    void lineDragged(qulonglong lineId);
    void selectAllRequested();
    void contextMenuRequested(qreal x, qreal y);
    void headerMenuRequested(qreal x, qreal y);
    void modelChanged();
    void contentYChanged();
    void contentHeightChanged();
    void contentXChanged();
    void viewportChanged();
    void columnWidthsChanged();
    void columnWidthsEdited();
    void rowHeightChanged();
    void painted();
    void accessibleNameChanged();
    void hoverToolTipChanged();
    void onFrameTicksChanged();
    void mutedNumberAndTimesChanged();

protected:
    void geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry) override;
    void keyPressEvent(QKeyEvent *event) override;
    void mousePressEvent(QMouseEvent *event) override;
    void mouseMoveEvent(QMouseEvent *event) override;
    void mouseReleaseEvent(QMouseEvent *event) override;
    void mouseDoubleClickEvent(QMouseEvent *event) override;
    void focusInEvent(QFocusEvent *event) override;
    void focusOutEvent(QFocusEvent *event) override;
    void hoverMoveEvent(QHoverEvent *event) override;
    void hoverLeaveEvent(QHoverEvent *event) override;
    void wheelEvent(QWheelEvent *event) override;

private:
    void modelLayoutChanged();
    void stateChanged();
    void announceState(bool activeMoved);
    void announceFold(qulonglong first);
    void updateRowHeight();
    void updateViewport();
    std::vector<double> widthsFor(double total) const;
    std::vector<double> layoutWidths() const { return widthsFor(m_viewport.width() - m_markWidth); }
    double columnLeft(const std::vector<double> &widths, int column) const;
    bool flexible(int modelColumn) const;
    // MUST KILL: mark is a magic int (0 none, 1 hidden block '+', else revealed '-')
    void drawBlockMark(QPainter *painter, double borderY, int mark, double width) const;
    void drawLabel(QPainter *painter, const QRectF &cell, int state, bool draft, const QVariantList &colours) const;
    void drawQcFlag(QPainter *painter, const QRectF &cell, const QColor &ink, bool current) const;
    void drawSpellMarks(QPainter *painter, const QRectF &cell, QString text, const QVariantList &marks) const;
    void drawCurrentSpellMark(QPainter *painter, const QRectF &cell, QString text, const QVariantList &mark) const;
    void drawReviewMarks(QPainter *painter, const QRectF &cell, QString text, const QVariantList &marks) const;
    void drawComparisonMarks(QPainter *painter, const QRectF &cell, const QString &text, const QVariantList &marks,
                             const QColor &outline) const;
    int modelColumn(int column) const;
    bool inEndColumn(qreal x) const;
    bool onFoldArrow(qreal x) const;
    void drawFoldArrow(QPainter *painter, const QRectF &cell, bool folded) const;

    QPointer<QAbstractItemModel> m_model;
    std::vector<QMetaObject::Connection> m_connections;
    GridGeometry m_geometry;
    qreal m_contentY = 0;
    qreal m_contentX = 0;
    qreal m_contentWidth = 0;
    QSizeF m_viewport;
    bool m_verticalBar = false;
    bool m_horizontalBar = false;
    std::map<int, double> m_userWidths;
    struct ColumnResize {
        int column;
        double pressX;
        double startWidth;
        bool changed = false;
    };
    std::optional<ColumnResize> m_resize;
    int m_lastPainted = 0;
    int m_currentColumn = -1;
    std::vector<int> m_columns;
    double m_markWidth = 0;
    QString m_accessibleName;
    QString m_hoverToolTip;
    QRectF m_hoverToolTipCell;
    void setHoverToolTip(std::optional<QPointF> at);
    void setHoverToolTip(const QString &tip, const QRectF &cell);
    double numberIndent() const { return m_qcMarked ? kQcFlagWidth : 0; }
    static constexpr double kQcFlagWidth = 12;
    double rowMarkGutter() const { return m_rowMarked ? kRowMarkGutter : 0; }
    static constexpr double kRowMarkGutter = 8;
    void drawRowMarks(QPainter *painter, const QRectF &cell, const QVariantList &colours) const;
    bool m_qcMarked = false;
    bool m_rowMarked = false;
    bool m_runsFolded = false;
    void updateColumns();
    void updateOnFrameTicks();
    QList<qreal> m_onFrameTicks;
    bool m_mutedNumberAndTimes = false;
    std::optional<core::LineId> m_dragLine;
    std::optional<core::LineId> m_announcedActive;
    int m_announcedSelected = 0;
    int m_announcedHidden = 0;
};

}
