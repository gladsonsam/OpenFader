import '../boot/host_transport.dart';
import '../core/plugin_access.dart';
import '../screens/recorder.dart' show RecorderStore;

/// A browser has no plugin screens.
PluginAccess? startPlugins(HostTransport? host, RecorderStore recorder) => null;
