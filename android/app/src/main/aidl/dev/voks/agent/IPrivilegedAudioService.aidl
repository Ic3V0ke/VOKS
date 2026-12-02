package dev.voks.agent;

import android.os.ParcelFileDescriptor;

interface IPrivilegedAudioService {
    int processUid() = 0;
    String runDiagnostics(boolean allowActiveCall) = 1;
    void startBridge(int route, int rateHz, boolean isolate, in ParcelFileDescriptor inbound, in ParcelFileDescriptor outbound) = 2;
    void stopBridge() = 3;
    void finishBridge(String reason) = 4;
    void destroy() = 16777114;
}
