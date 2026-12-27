// soapyiqd — SoapySDR module: MT7927/MT6639 IQ daemon (UDP) client.
//
// Receives 1024-word capture-window snapshots from the iqd daemon
// (daemon/iqd.py, running on the lab machine beside the mt7927-rawbar
// module) and serves them as an RX-only CF32 stream.
//
// Wire protocol v1 (see daemon/iqd.py): UDP datagrams with a 20-byte
// header {magic u32, seq u32, nwords u32, flags u32, snap_id u32}
// (little-endian) followed by nwords u32 words; a 1024-word snapshot is
// split into 256-word datagrams (flags bit0 = first of group).
//
// Sample decode (region 0 = 1024 consecutive path-0 samples; docs §6t):
// each u32 word holds I in [29:16], Q in [13:0], signed 14-bit, spare bits
// zero. Output: interleaved complex float32, normalized to [-1, 1).
//
// Device args:
//   bind  local UDP listen address (default 0.0.0.0; the iqd daemon must
//         target this host:port with --dest/--port)
//   port  local UDP port to listen on (default 52000)
//   rate  declared sample rate in Hz (default 40e6; follows the w1700k
//         reference law for BW20/m=3 (40 MHz << (3-m)), uncalibrated on
//         MT6639 — the ICAP tap currently emits DC idle markers, see
//         docs/roadmap.md item 1)
//
// SPDX-License-Identifier: MIT

#include <SoapySDR/Device.hpp>
#include <SoapySDR/Registry.hpp>
#include <SoapySDR/Logger.hpp>

#include <arpa/inet.h>
#include <netdb.h>
#include <netinet/in.h>
#include <poll.h>
#include <sys/socket.h>
#include <unistd.h>

#include <cerrno>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <deque>
#include <stdexcept>
#include <string>
#include <vector>

namespace {

constexpr uint32_t IQD_MAGIC = 0x49514431u; // "IQD1"
constexpr size_t IQD_HDR = 20;              // magic,seq,nwords,flags,snap_id
constexpr size_t IQD_SNAP_WORDS = 1024;     // region-0 snapshot
constexpr size_t IQD_MAX_DGRAM_WORDS = 256;
constexpr size_t IQD_MAX_SNAPS_QUEUED = 64; // decoded backlog cap (~65k cplx)

//! signed 14-bit -> float in [-1, 1)
inline float s14(uint32_t v)
{
    int32_t s = static_cast<int32_t>(v & 0x3FFFu);
    if (v & 0x2000u) s -= 0x4000;
    return static_cast<float>(s) / 8192.0f;
}

} // namespace

//! opaque single-stream handle
struct IQDStreamHandle
{
};

class SoapyIQD : public SoapySDR::Device
{
public:
    explicit SoapyIQD(const SoapySDR::Kwargs &args);
    ~SoapyIQD() override;

    // ---- identification ----
    SoapySDR::Kwargs getHardwareInfo(void) const override
    {
        SoapySDR::Kwargs info;
        info["hardware"] = "MT7927/MT6639 ICAP (via iqd UDP)";
        // Honest capability report: the vendor WM owns the RF front end.
        // Channel follows the association; there is no host-side tuning,
        // gain or filter-width control until the open firmware replaces
        // the WM (docs/roadmap.md items 4/5). The declared rate follows
        // the w1700k reference law (BW20/m=3 = 40 MSps), uncalibrated on
        // MT6639 (item 1).
        info["tuning"] = "none (vendor-WM owned; channel = association)";
        info["gain"] = "none (vendor-WM AGC only)";
        info["bandwidth"] = "20 MHz (association channel)";
        info["rate-note"] = "40 MSps per w1700k law, uncalibrated";
        return info;
    }

    // ---- sample rate (fixed, declared) ----
    double getSampleRate(const int direction,
                         const size_t channel) const override;
    std::vector<double> listSampleRates(const int direction,
                                        const size_t channel) const override;
    SoapySDR::RangeList getSampleRateRange(const int direction,
                                           const size_t channel) const override;
    void setSampleRate(const int direction, const size_t channel,
                       const double rate) override;

    // ---- streams (RX only, CF32) ----
    std::vector<std::string> getStreamFormats(const int direction,
                                              const size_t channel) const override;
    SoapySDR::Stream *setupStream(
        const int direction, const std::string &format,
        const std::vector<size_t> &channels = std::vector<size_t>(),
        const SoapySDR::Kwargs &args = SoapySDR::Kwargs()) override;
    void closeStream(SoapySDR::Stream *stream) override;
    size_t getStreamMTU(SoapySDR::Stream *stream) const override;
    int activateStream(SoapySDR::Stream *stream, const int flags,
                       const long long timeNs,
                       const size_t numElems) override;
    int readStream(SoapySDR::Stream *stream, void *const *buffs,
                   const size_t numElems, int &flags, long long &timeNs,
                   const long timeoutUs = 100000) override;

private:
    void checkRx(const int direction) const;
    bool openSocket(void);
    //! recv + reassemble; 1 = snapshot enqueued, 0 = data seen but group
    //! incomplete (keep polling), -1 = timeout/error (stop)
    int recvSnapshot(long timeoutUs);
    void decodeSnapshot(const std::vector<uint32_t> &words);
    void enqueue(std::deque<float> &&samples);

    std::string _bind;
    int _port = 52000;
    double _rate = 40e6;
    int _sock = -1;

    IQDStreamHandle _stream;
    SoapySDR::Stream *_streamPtr = nullptr;
    bool _streamOpen = false;

    // snapshot reassembly state
    uint32_t _expectSnap = 0;
    bool _haveExpect = false;
    std::vector<uint32_t> _groupWords;

    // decoded sample queue (interleaved I,Q floats)
    std::deque<float> _queue;
};

/***********************************************************************
 * implementation
 **********************************************************************/

SoapyIQD::SoapyIQD(const SoapySDR::Kwargs &args) : Device()
{
    // "bind" = local listen address (default any); "host" accepted as an
    // alias for compatibility. "port" = the local UDP port iqd targets.
    auto it = args.find("bind");
    if (it == args.end()) it = args.find("host");
    _bind = (it != args.end()) ? it->second : std::string("0.0.0.0");
    it = args.find("port");
    if (it != args.end()) _port = std::stoi(it->second);
    it = args.find("rate");
    if (it != args.end()) _rate = std::stod(it->second);
    if (!openSocket())
    {
        throw std::runtime_error("soapyiqd: socket setup failed: " +
                                 std::string(strerror(errno)));
    }
    // Stream is an incomplete type (forward-declared) — hand out an
    // opaque handle to our own storage via reinterpret_cast.
    _streamPtr = reinterpret_cast<SoapySDR::Stream *>(&_stream);
}

SoapyIQD::~SoapyIQD()
{
    if (_sock >= 0) ::close(_sock);
}

bool SoapyIQD::openSocket(void)
{
    _sock = ::socket(AF_INET, SOCK_DGRAM, 0);
    if (_sock < 0) return false;
    int one = 1;
    ::setsockopt(_sock, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one));
    // LISTEN model: the daemon (iqd) sends snapshots TO us, so we bind a
    // known local port and receive from any sender (v1: single daemon).
    // (A connect() model cannot work: the daemon's source port is ephemeral.)
    struct sockaddr_in addr {};
    addr.sin_family = AF_INET;
    addr.sin_port = htons(static_cast<uint16_t>(_port));
    if (_bind.empty() || _bind == "0.0.0.0")
    {
        addr.sin_addr.s_addr = INADDR_ANY;
    }
    else if (::inet_pton(AF_INET, _bind.c_str(), &addr.sin_addr) != 1)
    {
        struct hostent *he = ::gethostbyname(_bind.c_str());
        if (he == nullptr || he->h_addr_list[0] == nullptr) return false;
        std::memcpy(&addr.sin_addr, he->h_addr_list[0],
                    sizeof(addr.sin_addr));
    }
    if (::bind(_sock, reinterpret_cast<struct sockaddr *>(&addr),
               sizeof(addr)) < 0)
    {
        return false;
    }
    int bufSz = 4 * 1024 * 1024;
    ::setsockopt(_sock, SOL_SOCKET, SO_RCVBUF, &bufSz, sizeof(bufSz));
    return true;
}

void SoapyIQD::checkRx(const int direction) const
{
    if (direction != SOAPY_SDR_RX)
    {
        throw std::invalid_argument("soapyiqd: RX-only device");
    }
}

double SoapyIQD::getSampleRate(const int direction,
                               const size_t channel) const
{
    checkRx(direction);
    if (channel >= 1) throw std::out_of_range("soapyiqd: no channel 1");
    return _rate;
}

std::vector<double> SoapyIQD::listSampleRates(const int direction,
                                              const size_t channel) const
{
    checkRx(direction);
    if (channel >= 1) throw std::out_of_range("soapyiqd: no channel 1");
    return {_rate};
}

SoapySDR::RangeList SoapyIQD::getSampleRateRange(const int direction,
                                                 const size_t channel) const
{
    checkRx(direction);
    if (channel >= 1) throw std::out_of_range("soapyiqd: no channel 1");
    return {SoapySDR::Range(_rate, _rate)};
}

void SoapyIQD::setSampleRate(const int direction, const size_t channel,
                             const double rate)
{
    checkRx(direction);
    if (channel >= 1) throw std::out_of_range("soapyiqd: no channel 1");
    if (std::fabs(rate - _rate) > 1.0)
    {
        throw std::invalid_argument("soapyiqd: fixed sample rate " +
                                    std::to_string(_rate));
    }
}

std::vector<std::string> SoapyIQD::getStreamFormats(const int direction,
                                                    const size_t channel) const
{
    checkRx(direction);
    if (channel >= 1) throw std::out_of_range("soapyiqd: no channel 1");
    return {"CF32"};
}

SoapySDR::Stream *SoapyIQD::setupStream(
    const int direction, const std::string &format,
    const std::vector<size_t> &channels, const SoapySDR::Kwargs &args)
{
    (void)args;
    checkRx(direction);
    for (const auto c : channels)
    {
        if (c >= 1) throw std::out_of_range("soapyiqd: no channel 1");
    }
    if (format != "CF32")
    {
        throw std::invalid_argument("soapyiqd: stream format " + format +
                                    " not supported (CF32 only)");
    }
    if (_streamOpen)
    {
        throw std::runtime_error("soapyiqd: stream already open");
    }
    _streamOpen = true;
    _queue.clear();
    _groupWords.clear();
    _haveExpect = false;
    return _streamPtr;
}

void SoapyIQD::closeStream(SoapySDR::Stream *stream)
{
    if (stream != _streamPtr)
    {
        throw std::invalid_argument("soapyiqd: bad stream handle");
    }
    _streamOpen = false;
    _queue.clear();
    _groupWords.clear();
    _haveExpect = false;
}

size_t SoapyIQD::getStreamMTU(SoapySDR::Stream *stream) const
{
    if (stream != _streamPtr)
    {
        throw std::invalid_argument("soapyiqd: bad stream handle");
    }
    return IQD_SNAP_WORDS;
}

int SoapyIQD::activateStream(SoapySDR::Stream *stream, const int flags,
                             const long long timeNs, const size_t numElems)
{
    (void)flags;
    (void)timeNs;
    (void)numElems;
    if (stream != _streamPtr)
    {
        throw std::invalid_argument("soapyiqd: bad stream handle");
    }
    return 0; // no-op: the daemon pushes; we pull in readStream
}

int SoapyIQD::recvSnapshot(long timeoutUs)
{
    struct pollfd pfd {};
    pfd.fd = _sock;
    pfd.events = POLLIN;
    // poll() takes MILLISECONDS — convert (round up, cap one syscall at 5s)
    const int pollMs = timeoutUs <= 0
                           ? 0
                           : static_cast<int>(std::min<long>(
                                 (timeoutUs + 999) / 1000, 5000));
    const int pr = ::poll(&pfd, 1, pollMs);
    if (pr < 0)
    {
        if (errno == EINTR) return 0;
        return -1;
    }
    if (pr == 0) return -1; // timeout
    uint8_t buf[IQD_HDR + IQD_MAX_DGRAM_WORDS * 4];
    const ssize_t n = ::recv(_sock, buf, sizeof(buf), 0);
    if (n <= 0) return -1;
    if (static_cast<size_t>(n) < IQD_HDR) return 0;
    uint32_t magic, seq, nwords, flags, snapId;
    std::memcpy(&magic, buf + 0, 4);
    std::memcpy(&seq, buf + 4, 4);
    std::memcpy(&nwords, buf + 8, 4);
    std::memcpy(&flags, buf + 12, 4);
    std::memcpy(&snapId, buf + 16, 4);
    (void)seq;
    if (magic != IQD_MAGIC) return 0;
    if (nwords == 0 || nwords > IQD_MAX_DGRAM_WORDS) return 0;
    if (static_cast<size_t>(n) < IQD_HDR + nwords * 4) return 0;
    const bool first = (flags & 1u) != 0;
    if (first || !_haveExpect || snapId != _expectSnap)
    {
        // new group (a gap or resync drops the partial group)
        _groupWords.clear();
        _haveExpect = true;
        _expectSnap = snapId;
    }
    const uint32_t *w = reinterpret_cast<const uint32_t *>(buf + IQD_HDR);
    _groupWords.insert(_groupWords.end(), w, w + nwords);
    if (_groupWords.size() >= IQD_SNAP_WORDS)
    {
        _groupWords.resize(IQD_SNAP_WORDS);
        decodeSnapshot(_groupWords);
        _groupWords.clear();
        _expectSnap++;
        _haveExpect = false;
        return 1;
    }
    return 0; // group incomplete — keep polling
}

void SoapyIQD::decodeSnapshot(const std::vector<uint32_t> &words)
{
    std::deque<float> samples;
    for (const uint32_t w : words)
    {
        samples.push_back(s14(w >> 16)); // I
        samples.push_back(s14(w & 0x3FFFu)); // Q
    }
    enqueue(std::move(samples));
}

void SoapyIQD::enqueue(std::deque<float> &&samples)
{
    // backlog cap: drop oldest snapshots
    while (_queue.size() + samples.size() >
           IQD_MAX_SNAPS_QUEUED * IQD_SNAP_WORDS * 2)
    {
        _queue.pop_front();
    }
    for (float f : samples) _queue.push_back(f);
}

int SoapyIQD::readStream(SoapySDR::Stream *stream, void *const *buffs,
                         const size_t numElems, int &flags, long long &timeNs,
                         const long timeoutUs)
{
    (void)flags;
    (void)timeNs;
    if (stream != _streamPtr)
    {
        throw std::invalid_argument("soapyiqd: bad stream handle");
    }
    float *dst = static_cast<float *>(buffs[0]);
    const size_t needFloats = numElems * 2;
    size_t got = 0;
    auto t0 = std::chrono::steady_clock::now();
    const auto tEnd = t0 + std::chrono::microseconds(timeoutUs);
    while (got < needFloats)
    {
        if (_queue.empty())
        {
            const auto now = std::chrono::steady_clock::now();
            if (now >= tEnd) break;
            const long rem = std::chrono::duration_cast<
                std::chrono::microseconds>(tEnd - now).count();
            const int r = recvSnapshot(rem);
            if (r < 0) break; // timeout/error
            continue;         // r == 0: group incomplete, keep polling
        }
        const size_t take = std::min(needFloats - got, _queue.size());
        for (size_t i = 0; i < take; i++)
        {
            dst[got + i] = _queue.front();
            _queue.pop_front();
        }
        got += take;
    }
    if (got == 0) return SOAPY_SDR_TIMEOUT;
    return static_cast<int>(got / 2);
}

/***********************************************************************
 * factory + registration
 **********************************************************************/

static SoapySDR::KwargsList findIQD(const SoapySDR::Kwargs &args)
{
    (void)args;
    SoapySDR::Kwargs kwargs;
    kwargs["label"] = "mt7927-iqd";
    kwargs["driver"] = "soapyiqd";
    return {kwargs};
}

static SoapySDR::Device *makeIQD(const SoapySDR::Kwargs &args)
{
    return new SoapyIQD(args);
}

static SoapySDR::Registry registerIQD("iqd", &findIQD, &makeIQD,
                                      SOAPY_SDR_ABI_VERSION);