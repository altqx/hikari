#pragma once

#include "hikari/application/audio_devices.h"

#include <QObject>

#include <memory>

class QMediaDevices;

namespace hikari::backends {

// outputs() may run on any thread; the device watch starts on the thread that sets the changed callback.
class QtAudioDevices final : public QObject, public application::AudioDevicesPort {
    Q_OBJECT
public:
    explicit QtAudioDevices(QObject *parent = nullptr);
    ~QtAudioDevices() override;
    std::vector<application::SystemOutputDevice> outputs() const override;
    // Fires on device add/remove and default change, on the thread that made this object.
    void setChangedCallback(std::function<void()> changed) override;

private:
    void watch();

    std::unique_ptr<QMediaDevices> m_devices;
    std::function<void()> m_changed;
};

}
