import 'dart:ui' show AppLifecycleState;

/// Whether somebody can still see the window. One that only lost the focus is
/// seen, so what runs in it goes on and what is open stays open.
bool appInSight(AppLifecycleState? state) => switch (state) {
  null || AppLifecycleState.resumed || AppLifecycleState.inactive => true,
  AppLifecycleState.hidden ||
  AppLifecycleState.paused ||
  AppLifecycleState.detached => false,
};
