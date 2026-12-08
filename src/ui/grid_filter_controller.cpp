#include "grid_filter_controller.h"

#include <QScopedValueRollback>

namespace hikari::ui {

GridFilterController::GridFilterController(QString settingsFile, QObject *parent)
    : QObject(parent), m_ownedSettings(std::make_unique<SettingsStore>(std::move(settingsFile))),
      m_settings(m_ownedSettings.get())
{
    load();
    follow();
}

GridFilterController::GridFilterController(SettingsStore &settings, QObject *parent)
    : QObject(parent), m_settings(&settings)
{
    load();
    follow();
}

void GridFilterController::reload()
{
    load();
    emit changed();
}

void GridFilterController::settingsReset()
{
    reload();
}

void GridFilterController::follow()
{
    connect(m_settings, &SettingsStore::changed, this, [this](const QString &id) {
        static const QStringList kOwn{QStringLiteral("grid.filterBy"),        QStringLiteral("grid.filterStyles"),
                                      QStringLiteral("grid.filterInverted"),  QStringLiteral("grid.addToFilter"),
                                      QStringLiteral("grid.filterAfterLoad"), QStringLiteral("grid.ignoreFiltering")};
        if (!m_storing && kOwn.contains(id))
            reload();
    });
}

void GridFilterController::store(const char *id, const QVariant &value)
{
    const QScopedValueRollback storing(m_storing, true);
    m_settings->set(id, value);
}

void GridFilterController::load()
{
    m_filterBy = m_settings->integer("grid.filterBy");
    m_styles = m_settings->list("grid.filterStyles");
    m_inverted = m_settings->boolean("grid.filterInverted");
    m_addToFilter = m_settings->boolean("grid.addToFilter");
    m_afterLoad = m_settings->boolean("grid.filterAfterLoad");
    m_ignore = m_settings->boolean("grid.ignoreFiltering");
}

void GridFilterController::setInverted(bool on)
{
    m_inverted = on;
    store("grid.filterInverted", m_inverted);
    emit changed();
}

void GridFilterController::setAddToFilter(bool on)
{
    m_addToFilter = on;
    store("grid.addToFilter", m_addToFilter);
    emit changed();
}

void GridFilterController::setAfterLoad(bool on)
{
    m_afterLoad = on;
    store("grid.filterAfterLoad", m_afterLoad);
    emit changed();
}

void GridFilterController::setIgnoreInActions(bool on)
{
    m_ignore = on;
    store("grid.ignoreFiltering", m_ignore);
    emit changed();
}

void GridFilterController::setFilterBy(int bit, bool on)
{
    m_filterBy = on ? (m_filterBy | bit) : (m_filterBy & ~bit);
    store("grid.filterBy", m_filterBy);
    emit changed();
}

void GridFilterController::setStyle(const QString &name, bool on)
{
    m_styles.removeAll(name);
    if (on)
        m_styles << name;
    if (m_styles.isEmpty())
        m_filterBy &= ~1;
    else
        m_filterBy |= 1;
    store("grid.filterStyles", m_styles);
    store("grid.filterBy", m_filterBy);
    emit changed();
}

}
