import 'package:flutter/foundation.dart';

import 'join_link.dart';
import 'remote_access.dart';

/// Lets the owner of this computer show a code that another device joins with.
/// Codes are only made while the page is open.
abstract interface class JoinHostStore implements Listenable {
  /// Null until the server has answered.
  RemoteAccessView? get access;
  bool get appAccess;

  /// The name given to it on the mixer, or else its number.
  String labelOf(RemoteControlTarget target);

  /// What a musician can be given. A send without levels of its own is no mix.
  List<RemoteControlTarget> get mixes;

  /// The strips of a mix. A stereo one can have two.
  Set<String> mixStrips(String key);

  /// Null while there is none to show.
  JoinLink? get link;

  /// How long [link] works, and from when.
  DateTime? get since;
  Duration get lifetime;

  /// When a device last joined with a code of this page.
  DateTime? get joinedAt;

  RemoteRole get role;
  Set<String> get strips;

  /// Whether enough is chosen for [role].
  bool get complete;

  /// Whether joining makes other new devices start without rights.
  bool get protectsNew;

  /// The address for a browser. Null while there is none.
  String? get webAddress;

  /// Why there cannot be one, or null.
  String? get webReason;
  bool get passwordRequired;
  bool get busy;
  String? get error;

  void open();
  void close();

  /// A musician starts with every channel, so only the mix is left to choose.
  void choose(RemoteRole role);
  void chooseStrips(Set<String> strips);

  /// Changes what a joined device can do.
  Future<void> applyAccess(RemoteAccessEdit edit);
  Future<void> removeDevice(String id);
  Future<void> startAppAccess();
  Future<void> startWebAccess();
}
