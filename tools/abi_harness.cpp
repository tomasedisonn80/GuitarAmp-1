// ABI conformance harness: loads the Rust .so exactly like a VST3 host.
// Built against the official pluginterfaces headers; validation only, not part
// of the plug-in (which is 100% Rust).
#include <cstdio>
#include <cstring>
#include <cmath>
#include <cstdint>
#include <vector>
#include <dlfcn.h>

#include "pluginterfaces/base/funknown.h"
#include "pluginterfaces/base/ipluginbase.h"
#include "pluginterfaces/base/ibstream.h"
#include "pluginterfaces/vst/ivstcomponent.h"
#include "pluginterfaces/vst/ivstaudioprocessor.h"
#include "pluginterfaces/vst/ivsteditcontroller.h"
#include "pluginterfaces/vst/ivstunits.h"
#include "pluginterfaces/vst/ivstmidicontrollers.h"
#include "pluginterfaces/vst/ivstprocesscontext.h"
#include "pluginterfaces/vst/ivstmessage.h"
#include "pluginterfaces/vst/vstspeaker.h"

using namespace Steinberg;
using namespace Steinberg::Vst;

// The SDK normally links the interface ids from coreiids.cpp; the header-only
// copy does not ship it, so spell them out with the same bytes as the Rust side.
static const char IID_COMPONENT[] =
    "\xE8\x31\xFF\x31\xF2\xD5\x43\x01\x92\x8E\xBB\xEE\x25\x69\x78\x02";
static const char IID_AUDIO_PROCESSOR[] =
    "\x42\x04\x3F\x99\xB7\xDA\x45\x3C\xA5\x69\xE7\x9D\x9A\xAE\xC3\x3D";
static const char IID_EDIT_CONTROLLER[] =
    "\xDC\xD7\xBB\xE3\x77\x42\x44\x8D\xA8\x74\xAA\xCC\x97\x9C\x75\x9E";
static const char IID_UNIT_INFO[] =
    "\x3D\x4B\xD6\xB5\x91\x3A\x4F\xD2\xA8\x86\xE7\x68\xA5\xEB\x92\xC1";
static const char IID_PROGRAM_LIST_DATA[] =
    "\x86\x83\xB0\x1F\x7B\x35\x4F\x70\xA2\x65\x1D\xEC\x35\x3A\xF4\xFF";
static const char IID_MIDI_MAPPING[] =
    "\xDF\x0F\xF9\xF7\x49\xB7\x46\x69\xB6\x3A\xB7\x32\x7A\xDB\xF5\xE5";
static const char IID_CONNECTION_POINT[] =
    "\x70\xA4\x15\x6F\x6E\x6E\x40\x26\x98\x91\x48\xBF\xAA\x60\xD8\xD1";
static const char IID_CONTEXT_REQ[] =
    "\x2A\x65\x43\x03\xEF\x76\x4E\x3D\x95\xB5\xFE\x83\x73\x0E\xF6\xD0";
static const char IID_PLUGIN_FACTORY2[] =
    "\x00\x07\xB6\x50\xF2\x4B\x4C\x0B\xA4\x64\xED\xB9\xF0\x0B\x2A\xBB";

static int g_fail = 0;
static int g_pass = 0;
#define CHECK(cond, msg)                            \
    do {                                            \
        if (!(cond)) {                              \
            printf("FAIL  %s\n", msg);              \
            g_fail++;                               \
        } else {                                    \
            printf("ok    %s\n", msg);              \
            g_pass++;                               \
        }                                           \
    } while (0)

class MemStream : public IBStream {
public:
    std::vector<char> data;
    int64 pos = 0;

    tresult PLUGIN_API queryInterface(const TUID, void** obj) override {
        if (obj) *obj = nullptr;
        return kNoInterface;
    }
    uint32 PLUGIN_API addRef() override { return 1; }
    uint32 PLUGIN_API release() override { return 1; }

    tresult PLUGIN_API read(void* buffer, int32 numBytes, int32* numBytesRead) override {
        int32 avail = (int32)data.size() - (int32)pos;
        int32 n = numBytes < avail ? numBytes : avail;
        if (n < 0) n = 0;
        if (n > 0) memcpy(buffer, data.data() + pos, (size_t)n);
        pos += n;
        if (numBytesRead) *numBytesRead = n;
        return kResultOk;
    }
    tresult PLUGIN_API write(void* buffer, int32 numBytes, int32* numBytesWritten) override {
        if (pos + numBytes > (int64)data.size()) data.resize((size_t)(pos + numBytes));
        memcpy(data.data() + pos, buffer, (size_t)numBytes);
        pos += numBytes;
        if (numBytesWritten) *numBytesWritten = numBytes;
        return kResultOk;
    }
    tresult PLUGIN_API seek(int64 p, int32 mode, int64* result) override {
        int64 base = mode == kIBSeekSet ? 0 : (mode == kIBSeekCur ? pos : (int64)data.size());
        pos = base + p;
        if (pos < 0) pos = 0;
        if (pos > (int64)data.size()) data.resize((size_t)pos);
        if (result) *result = pos;
        return kResultOk;
    }
    tresult PLUGIN_API tell(int64* p) override {
        if (p) *p = pos;
        return kResultOk;
    }
};

typedef bool (*ModuleEntryFn)(void*);
typedef bool (*ModuleExitFn)();
typedef IPluginFactory* (*GetFactoryFn)();

static double blockRms(const float* l, const float* r, int n) {
    double acc = 0;
    for (int i = 0; i < n; i++) acc += (double)l[i] * l[i] + (double)r[i] * r[i];
    return std::sqrt(acc / (2.0 * n));
}

int main(int argc, char** argv) {
    if (argc < 2) {
        printf("usage: %s path/to/libampforge.so\n", argv[0]);
        return 2;
    }
    void* lib = dlopen(argv[1], RTLD_NOW | RTLD_LOCAL);
    if (!lib) {
        printf("FAIL  dlopen: %s\n", dlerror());
        return 1;
    }
    printf("ok    dlopen %s\n", argv[1]);
    g_pass++;

    auto entry = (ModuleEntryFn)dlsym(lib, "ModuleEntry");
    auto exitFn = (ModuleExitFn)dlsym(lib, "ModuleExit");
    auto getFactory = (GetFactoryFn)dlsym(lib, "GetPluginFactory");
    CHECK(entry && exitFn && getFactory, "entry points exported");
    if (!entry || !exitFn || !getFactory) return 1;
    CHECK(entry(nullptr), "ModuleEntry");
    CHECK(exitFn(), "ModuleExit");

    IPluginFactory* factory = getFactory();
    CHECK(factory != nullptr, "GetPluginFactory");
    if (!factory) return 1;

    PFactoryInfo fi;
    memset(&fi, 0, sizeof(fi));
    CHECK(factory->getFactoryInfo(&fi) == kResultOk, "getFactoryInfo");
    CHECK(strcmp(fi.vendor, "AmpForge Audio") == 0, "vendor name");
    printf("      vendor=%s url=%s classes=%d\n", fi.vendor, fi.url, factory->countClasses());

    CHECK(factory->countClasses() == 2, "two classes");
    IPluginFactory2* factory2 = nullptr;
    CHECK(factory->queryInterface(IID_PLUGIN_FACTORY2, (void**)&factory2) == kResultOk && factory2,
          "query IPluginFactory2");
    PClassInfo2 ci0, ci1;
    memset(&ci0, 0, sizeof(ci0));
    memset(&ci1, 0, sizeof(ci1));
    CHECK(factory2->getClassInfo2(0, &ci0) == kResultOk, "class 0 info");
    CHECK(factory2->getClassInfo2(1, &ci1) == kResultOk, "class 1 info");
    factory2->release();
    printf("      class0=%s cat=%s sub=%s\n", ci0.name, ci0.category, ci0.subCategories);
    printf("      class1=%s cat=%s\n", ci1.name, ci1.category);

    // ---- Component -------------------------------------------------------
    IComponent* comp = nullptr;
    tresult r = factory->createInstance(ci0.cid, IID_COMPONENT, (void**)&comp);
    CHECK(r == kResultOk && comp, "create component");
    if (!comp) return 1;
    CHECK(comp->initialize(nullptr) == kResultOk, "component initialize");

    TUID controllerCid;
    memset(controllerCid, 0, 16);
    CHECK(comp->getControllerClassId(controllerCid) == kResultOk, "getControllerClassId");
    CHECK(memcmp(controllerCid, ci1.cid, 16) == 0, "controller cid matches class 1");

    IAudioProcessor* ap = nullptr;
    CHECK(comp->queryInterface(IID_AUDIO_PROCESSOR, (void**)&ap) == kResultOk && ap,
          "query IAudioProcessor");
    IUnitInfo* ui = nullptr;
    CHECK(comp->queryInterface(IID_UNIT_INFO, (void**)&ui) == kResultOk && ui,
          "query IUnitInfo on component");
    IMidiMapping* mm = nullptr;
    CHECK(comp->queryInterface(IID_MIDI_MAPPING, (void**)&mm) == kResultOk && mm,
          "query IMidiMapping");
    IConnectionPoint* cp = nullptr;
    CHECK(comp->queryInterface(IID_CONNECTION_POINT, (void**)&cp) == kResultOk && cp,
          "query IConnectionPoint");
    IProcessContextRequirements* pcr = nullptr;
    CHECK(comp->queryInterface(IID_CONTEXT_REQ, (void**)&pcr) == kResultOk && pcr,
          "query IProcessContextRequirements");
    if (pcr) {
        uint32 req = pcr->getProcessContextRequirements();
        CHECK((req & IProcessContextRequirements::kNeedTempo) != 0, "needs tempo");
        pcr->release();
    }

    CHECK(comp->getBusCount(kAudio, kInput) == 1, "one audio input bus");
    CHECK(comp->getBusCount(kAudio, kOutput) == 1, "one audio output bus");
    BusInfo bi;
    memset(&bi, 0, sizeof(bi));
    CHECK(comp->getBusInfo(kAudio, kInput, 0, bi) == kResultOk, "getBusInfo");
    printf("      in bus: %d channels, name ok=%d\n", bi.channelCount, bi.name[0] != 0);
    CHECK(bi.channelCount == 2, "stereo input bus");

    SpeakerArrangement inArr = 0, outArr = 0;
    CHECK(ap->getBusArrangement(kInput, 0, inArr) == kResultOk, "getBusArrangement in");
    CHECK(ap->getBusArrangement(kOutput, 0, outArr) == kResultOk, "getBusArrangement out");

    CHECK(inArr == SpeakerArr::kStereo && outArr == SpeakerArr::kStereo, "stereo arrangements");
    SpeakerArrangement mono = SpeakerArr::kMono;
    CHECK(ap->setBusArrangements(&mono, 1, &mono, 1) == kResultOk, "accept mono in/out");
    SpeakerArrangement stereo = SpeakerArr::kStereo;
    CHECK(ap->setBusArrangements(&stereo, 1, &stereo, 1) == kResultOk, "accept stereo in/out");
    SpeakerArrangement quad = SpeakerArr::k40Music;
    CHECK(ap->setBusArrangements(&quad, 1, &stereo, 1) == kResultFalse, "reject quadro");
    CHECK(ap->canProcessSampleSize(kSample32) == kResultTrue, "kSample32 supported");
    CHECK(ap->canProcessSampleSize(kSample64) == kResultFalse, "kSample64 rejected");

    const int N = 256;
    ProcessSetup setup{kRealtime, kSample32, N, 48000.0};
    CHECK(ap->setupProcessing(setup) == kResultOk, "setupProcessing 48k/256");
    CHECK(comp->setActive(true) == kResultOk, "setActive(true)");
    CHECK(ap->setProcessing(true) == kResultOk, "setProcessing(true)");
    uint32 latency = ap->getLatencySamples();
    printf("      reported latency: %u samples\n", latency);
    CHECK(latency < 200, "latency is small and plausible");

    float* inL = new float[N];
    float* inR = new float[N];
    float* outL = new float[N];
    float* outR = new float[N];
    float* inPtrs[2] = {inL, inR};
    float* outPtrs[2] = {outL, outR};
    AudioBusBuffers inBus{};
    inBus.numChannels = 2;
    inBus.channelBuffers32 = inPtrs;
    AudioBusBuffers outBus{};
    outBus.numChannels = 2;
    outBus.channelBuffers32 = outPtrs;
    ProcessData pd{};
    pd.processMode = kRealtime;
    pd.symbolicSampleSize = kSample32;
    pd.numSamples = N;
    pd.numInputs = 1;
    pd.numOutputs = 1;
    pd.inputs = &inBus;
    pd.outputs = &outBus;

    memset(inL, 0, sizeof(float) * N);
    memset(inR, 0, sizeof(float) * N);
    for (int b = 0; b < 4; b++) CHECK(ap->process(pd) == kResultOk, "process silence");
    double silPeak = 0;
    for (int i = 0; i < N; i++) silPeak = std::max(silPeak, (double)std::fabs(outL[i]));
    printf("      silence peak %.3e\n", silPeak);
    CHECK(silPeak < 1e-6, "silence produces no output");

    for (int i = 0; i < N; i++) {
        double t = (double)(i) / 48000.0;
        inL[i] = (float)(0.25 * sin(2 * M_PI * 196.0 * t) + 0.12 * sin(2 * M_PI * 392.0 * t));
        inR[i] = inL[i];
    }
    double peak = 0, rms = 0;
    bool finite = true;
    for (int b = 0; b < 24; b++) {
        CHECK(ap->process(pd) == kResultOk, "process tone");
        for (int i = 0; i < N; i++) {
            finite = finite && std::isfinite(outL[i]) && std::isfinite(outR[i]);
            peak = std::max(peak, (double)std::fabs(outL[i]));
        }
        rms = blockRms(outL, outR, N);
    }
    printf("      processed peak=%.4f rms=%.4f\n", peak, rms);
    CHECK(finite, "output is finite");
    CHECK(rms > 0.002, "output is audible");
    CHECK(peak < 4.0, "output does not explode");
    CHECK(ap->getTailSamples() == kInfiniteTail, "infinite tail reported");
    ParamID midiId = 0;
    CHECK(mm->getMidiControllerAssignment(0, 0, 11, midiId) == kResultOk && midiId > 0,
          "MIDI CC 11 mapped");

    // ---- Controller ------------------------------------------------------
    IEditController* ctrl = nullptr;
    r = factory->createInstance(controllerCid, IID_EDIT_CONTROLLER, (void**)&ctrl);
    CHECK(r == kResultOk && ctrl, "create controller");
    if (!ctrl) return 1;
    CHECK(ctrl->initialize(nullptr) == kResultOk, "controller initialize");
    int32 nParams = ctrl->getParameterCount();
    printf("      parameters: %d\n", nParams);
    CHECK(nParams > 100, "many parameters");

    int titled = 0, defaultsOk = 0;
    for (int32 i = 0; i < nParams; i++) {
        ParameterInfo pi;
        memset(&pi, 0, sizeof(pi));
        if (ctrl->getParameterInfo(i, pi) != kResultOk) continue;
        if (pi.title[0] != 0) titled++;
        if (pi.defaultNormalizedValue >= 0.0 && pi.defaultNormalizedValue <= 1.0) defaultsOk++;
        if (pi.id != (ParamID)i) {
            printf("FAIL  parameter %d reports id %u\n", i, pi.id);
            g_fail++;
        }
    }
    CHECK(titled == nParams, "every parameter has a title");
    CHECK(defaultsOk == nParams, "every default is normalised");

    ParameterInfo p0{};
    CHECK(ctrl->getParameterInfo(0, p0) == kResultOk, "parameter 0 info");
    char16 str[128];
    memset(str, 0, sizeof(str));
    CHECK(ctrl->getParamStringByValue(0, 0.5, str) == kResultOk && str[0] != 0,
          "format parameter value");
    ParamValue back = 0;
    CHECK(ctrl->getParamValueByString(0, str, back) == kResultOk, "parse parameter value");
    CHECK(std::fabs(back - 0.5) < 0.02, "value round trips through the string");
    ParamValue n0 = ctrl->getParamNormalized(0);
    CHECK(n0 > -1e-9 && n0 < 1 + 1e-9, "normalised value in range");

    // ---- Program list ----------------------------------------------------
    if (ui) {
        CHECK(ui->getUnitCount() >= 1, "unit count");
        UnitInfo uinfo{};
        CHECK(ui->getUnitInfo(0, uinfo) == kResultOk, "unit info");
        CHECK(ui->getProgramListCount() >= 1, "program list count");
        ProgramListInfo pli{};
        CHECK(ui->getProgramListInfo(0, pli) == kResultOk, "program list info");
        printf("      program list '%s' with %d programs\n", "Factory", pli.programCount);
        CHECK(pli.programCount > 20, "many factory programs");
        char16 pname[128];
        memset(pname, 0, sizeof(pname));
        CHECK(ui->getProgramName(0, 0, pname) == kResultOk && pname[0] != 0,
              "program 0 has a name");
    }

    // ---- State round trip ------------------------------------------------
    IUnitInfo* cui = nullptr;
    CHECK(ctrl->queryInterface(IID_UNIT_INFO, (void**)&cui) == kResultOk && cui,
          "controller IUnitInfo");
    IProgramListData* pld = nullptr;
    CHECK(ctrl->queryInterface(IID_PROGRAM_LIST_DATA, (void**)&pld) == kResultOk && pld,
          "IProgramListData");
    if (pld) {
        CHECK(pld->programDataSupported(0) == kResultTrue, "program data supported");
        MemStream ps;
        CHECK(pld->getProgramData(0, 0, &ps) == kResultOk && ps.data.size() > 20,
              "getProgramData writes a blob");
        MemStream ps2;
        ps2.data = ps.data;
        CHECK(pld->setProgramData(0, 3, &ps2) == kResultOk, "setProgramData reads it back");
        pld->release();
    }

    MemStream st;
    CHECK(ctrl->getState(&st) == kResultOk && st.data.size() > 600, "controller getState");
    printf("      state blob: %zu bytes\n", st.data.size());
    ParamValue before = ctrl->getParamNormalized(1);
    ctrl->setParamNormalized(1, 0.9);
    ParamValue moved = ctrl->getParamNormalized(1);
    CHECK(std::fabs(moved - 0.9) < 1e-6, "setParamNormalized updates the model");
    st.pos = 0;
    CHECK(ctrl->setState(&st) == kResultOk, "controller setState");
    ParamValue after = ctrl->getParamNormalized(1);
    CHECK(std::fabs(after - before) < 1e-5, "setState restores the saved value");

    MemStream cst;
    CHECK(comp->getState(&cst) == kResultOk && cst.data.size() > 600, "component getState");
    cst.pos = 0;
    CHECK(ctrl->setComponentState(&cst) == kResultOk, "controller setComponentState");

    // ---- Live edit through the connection point --------------------------
    IConnectionPoint* ccp = nullptr;
    CHECK(ctrl->queryInterface(IID_CONNECTION_POINT, (void**)&ccp) == kResultOk && ccp,
          "controller IConnectionPoint");
    if (ccp && cp) {
        CHECK(ccp->connect(cp) == kResultOk, "connect controller to component");
        for (int i = 0; i < N; i++) {
            double t = (double)i / 48000.0;
            inL[i] = (float)(0.2 * sin(2 * M_PI * 196.0 * t));
            inR[i] = inL[i];
        }
        double loud = 0;
        ctrl->setParamNormalized(45, 0.9);  // amp A gain
        for (int b = 0; b < 16; b++) {
            ap->process(pd);
            loud = std::max(loud, blockRms(outL, outR, N));
        }
        double quiet = 0;
        ctrl->setParamNormalized(45, 0.05);
        for (int b = 0; b < 16; b++) {
            ap->process(pd);
            quiet = blockRms(outL, outR, N);
        }
        printf("      connected edit: loud=%.4f quiet=%.4f\n", loud, quiet);
        CHECK(loud > quiet, "projected level follows the connected edit");
        // The limiter compresses both settings to a similar level, so verify
        // the parameter itself landed in the *processor's* state.
        MemStream cs;
        CHECK(comp->getState(&cs) == kResultOk && cs.data.size() > 12 + 46 * 4,
              "component state readable");
        float gainValue = 0;
        if (cs.data.size() > 12 + 46 * 4)
            memcpy(&gainValue, cs.data.data() + 12 + 45 * 4, 4);
        // The last edit was normalised 0.05 -> plain 0.5 on the 0..10 gain.
        printf("      processor-side amp gain now %.3f (want 0.5)\n", gainValue);
        CHECK(std::fabs(gainValue - 0.5f) < 0.02f, "controller edits reach the processor state");
        ccp->disconnect(cp);
        ccp->release();
    }
    if (cp) cp->release();

    // ---- Teardown --------------------------------------------------------
    ap->setProcessing(false);
    comp->setActive(false);
    ap->release();
    if (ui) ui->release();
    if (mm) mm->release();
    ctrl->release();
    comp->release();
    factory->release();
    CHECK(exitFn(), "ModuleExit after use");
    dlclose(lib);
    delete[] inL; delete[] inR; delete[] outL; delete[] outR;

    printf("\n%d passed, %d failed\n", g_pass, g_fail);
    return g_fail == 0 ? 0 : 1;
}
