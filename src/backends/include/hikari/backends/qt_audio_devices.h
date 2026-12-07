#pragma once

#include "hikari/application/audio_devices.h"

#include <QObject>

#include <memory>

class QMediaDevices;

namespace hikari::backends {

class QtAudioDevices final : public QObject, public application::AudioDevicesPort {
    Q_OBJECT
public:
    explicit QtAudioDevices(QObject *parent = nullptr);
    ~QtAudioDevices() override;
    // Needs no instance, so it may run on any thread and outlive every QtAudioDevices.
    static std::vector<application::SystemOutputDevice> systemOutputs();
    std::vector<application::SystemOutputDevice> outputs() const override;
    // Fires on device add/remove and default change, on the thread that made this object.
    void setChangedCallback(std::function<void()> changed) override;

private:
    void watch();

    std::unique_ptr<QMediaDevices> m_devices;
    std::function<void()> m_changed;
};

}
