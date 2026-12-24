import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

/// The open page in the address of a browser, such as `#/recorder`. Loading it
/// again opens the same page, and a bookmark leads to it.
class BrowserPlace with WidgetsBindingObserver {
  BrowserPlace._();
  static final BrowserPlace? instance = kIsWeb ? BrowserPlace._() : null;

  String? _asked, _shown;

  /// An address that was typed or chosen while the app runs.
  ValueChanged<String>? onAsked;

  /// Before the app is there, which would open such addresses itself.
  void start() {
    WidgetsBinding.instance.addObserver(this);
    final place = WidgetsBinding.instance.platformDispatcher.defaultRouteName;
    if (place.length > 1 && place.startsWith('/')) _asked = place;
  }

  /// The page the app was opened with, once.
  String? take() {
    final asked = _asked;
    _asked = null;
    return asked;
  }

  /// Not before the page that was asked for is open, or it would be lost.
  void show(String place) {
    if (_asked != null || place == _shown) return;
    _shown = place;
    SystemNavigator.routeInformationUpdated(
      uri: Uri.parse(place),
      replace: true,
    );
  }

  @override
  Future<bool> didPushRouteInformation(
    RouteInformation routeInformation,
  ) async {
    _shown = null;
    onAsked?.call(routeInformation.uri.path);
    return true;
  }
}
