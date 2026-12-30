import '../core/app_updates.dart';
import 'desktop_integration.dart';

/// A browser gets the pages of the computer that it opens.
AppUpdates? createAppUpdates({
  required DesktopIntegration? desktop,
  required bool Function() automatic,
  required String? Function() busy,
}) => null;
