import '../core/access_limits.dart';
import '../mixer/components/banks.dart' show hasMixTools;
import '../mixer/controller.dart';
import '../mixer/surface_layout.dart' show BarItem;

/// The keys for what the connected mixer does not have, and for what the host
/// or the access limits of this device, in [blocked], do not let it use. Null
/// while that is not known yet.
Set<BarItem>? closedKeys(MixerController mixer, Set<String> blocked) {
  final engine = mixer.store.engine;
  final policy = engine.clientPolicy;
  if (!engine.connected || !engine.capsReady || policy?.waiting == true) {
    return null;
  }
  return {
    if (engine.fx.isEmpty && engine.fxSlotCount == 0 && !engine.fxAsControls ||
        policy?.allowMain == false)
      BarItem.effects,
    if (engine.routingCaps['supported'] == false ||
        policy?.allowsPatching == false)
      BarItem.routing,
    if (policy?.allowsSharedChanges == false) BarItem.scenes,
    if (policy?.allowRename == false ||
        blocked.contains(AccessFamily.channelId.key))
      BarItem.names,
    if (policy?.allowsSolo == false ||
        blocked.contains(AccessFamily.channelSolo.key))
      BarItem.solo,
    if (!hasMixTools(mixer)) BarItem.mixTools,
  };
}
