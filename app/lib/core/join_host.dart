import 'package:flutter/foundation.dart';

import 'join_link.dart';
import 'remote_access.dart';

/// Lets the owner of this computer say who may connect to it, and show a code
/// that another device joins with. Codes are only made while that page is open.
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

  /// The code for the app. Null while there is none to show.
  JoinLink? get link;

  /// The same code for a browser, so it needs no app. It never gives full
  /// access, and it is null while web access is off.
  String? get webLink;

  /// How long [link] and [webLink] work, and from when.
  DateTime? get since;
  Duration get lifetime;

  /// When a device last joined with a code of this page.
  DateTime? get joinedAt;

  RemoteRole get role;
  Set<String> get strips;

  /// Whether enough is chosen for [role]. A musician needs a mix, unless the
  /// mixer has none.
  bool get complete;

  /// Whether joining makes other new devices start without rights.
  bool get protectsNew;

  /// The address for a browser. Null while there is none.
  String? get webAddress;

  /// Why there cannot be one, or null.
  String? get webReason;

  /// Why app or browser access is wanted but could not start, or null.
  String? get appProblem;
  String? get webProblem;
  bool get passwordRequired;
  bool get busy;
  String? get error;

  /// [keep] what was chosen, when only the page was away.
  void open({bool keep = false});
  void close();

  /// A musician starts with every channel, so only the mix is left to choose.
  /// With more than one mix it is chosen on the device.
  void choose(RemoteRole role);
  void chooseStrips(Set<String> strips);

  /// Changes what a joined device can do.
  Future<void> applyAccess(RemoteAccessEdit edit);
  Future<void> removeDevice(String id);
  Future<void> startAppAccess();
  Future<void> startWebAccess();
  Future<void> stopAppAccess();
  Future<void> stopWebAccess();

  /// The port for the app. Null while there is none.
  int? get appPort;

  /// An empty one removes it. Either way every joined device is removed. False
  /// when it was not saved.
  Future<bool> setPassword(String password);

  /// Keeps [access] and the switches current while a page shows them.
  void watch();
  void unwatch();
}

/// Asks for channels to be chosen on their strips. The page that asked closes
/// for it and is opened again with the answer.
class StripsAsked {
  const StripsAsked(this.from, this.chosen, {this.device});
  final Set<String> from, chosen;

  /// The joined device it is for, or null for the next one.
  final RemoteAccessDraft? device;

  StripsAsked answered(Set<String> strips) =>
      StripsAsked(from, strips, device: device);
}
