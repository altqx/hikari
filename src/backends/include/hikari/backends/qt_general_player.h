#pragma once

#include "hikari/application/general_player.h"

#include <QMediaPlayer>
#include <QObject>
#include <QTimer>
#include <QVideoFrame>

#include <chrono>
#include <memory>
#include <mutex>
#include <optional>

namespace hikari::backends {

// Loads Qt Multimedia's backend on the first open, seek or play, not before.
class QtGeneralPlayer : public QObject, public application::GeneralPlayerPort {
    Q_OBJECT
public:
    explicit QtGeneralPlayer(bool useAudioOutput = true, QObject *parent = nullptr);
    ~QtGeneralPlayer() override;

    void open(const std::string &path, Opened done) override;
    void seek(std::int64_t us, Seeked done) override;
    void play() override;
    void pause() override;
    void stop() override;
    bool selectAudioTrack(int index) override;
    bool selectSubtitleTrack(int index) override;
    application::PlaybackState playbackState() const override;
    application::MediaStatus mediaStatus() const override;
    double bufferProgress() const override;
    application::PlayerClock clock() const override;
    application::MediaDescription description() const override;
    std::uint64_t generation() const override { return m_generation; }
    void setVolume(double linear) override;
    double volume() const { return m_volume; }

    // Empty or unlisted id: the system default. Applies mid-playback; call it again when the
    // device list changes, since Qt stays on a removed device.
    void setOutputDevice(const std::string &id);
    const std::string &outputDeviceRequest() const { return m_outputRequest; }
    // Empty without an audio output, which is made with the backend.
    std::string outputDeviceId() const;
    bool backendLoaded() const { return m_engine != nullptr; }

    std::uint64_t deliveredFrames() const { return m_delivered; }
    void setFrameDeadline(std::chrono::milliseconds deadline) { m_frameDeadline.setInterval(deadline); }
    std::uint64_t receivedFrames() const;
    // Frames a newer one replaced before this object's thread took them.
    std::uint64_t supersededFrames() const;

signals:
    void frameDelivered(const QVideoFrame &frame);
    void subtitleTextChanged(const QString &text);
    void stateChanged();

private:
    void onStatus(QMediaPlayer::MediaStatus status);
    void onFrame(const QVideoFrame &frame);
    void deliver(const QVideoFrame &frame);
    void forgetSeek();
    void takeFrame();
    void dropWaitingFrame();
    void failOpen(application::PlayerError error);
    void missFrameDeadline();
    void awaitOpeningFrame();
    void startSeek(std::int64_t us);
    application::MediaDescription describe() const;
    struct Engine;
    Engine &engine();
    void applyOutputDevice();

    std::unique_ptr<Engine> m_engine;
    bool m_useAudioOutput = true;
    std::string m_outputRequest;
    std::uint64_t m_generation = 0;
    std::uint64_t m_epoch = 0;
    std::uint64_t m_delivered = 0;
    std::uint64_t m_mediaFrames = 0;
    bool m_awaitingOpeningFrame = false;
    std::optional<std::int64_t> m_lastFrameUs;
    QTimer m_frameDeadline;
    Opened m_pendingOpen;
    struct PendingSeek {
        std::uint64_t generation;
        std::int64_t requestedUs;
        std::optional<std::int64_t> previousUs;
        Seeked done;
    };
    std::optional<PendingSeek> m_pendingSeek;
    QVideoFrame m_heldBack;
    QTimer m_seekFallback;
    application::PlayerClock m_clock;
    double m_volume = 1.0;
    struct Slot {
        std::mutex mutex;
        QVideoFrame frame;
        bool queued = false;
        bool alive = true;
        std::uint64_t received = 0;
        std::uint64_t superseded = 0;
    };
    std::shared_ptr<Slot> m_slot = std::make_shared<Slot>();
};

}
