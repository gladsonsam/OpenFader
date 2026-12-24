final _began = DateTime.now();
final _since = Stopwatch()..start();

/// The time for measuring how long something takes. It runs on when somebody
/// sets the clock of the device, or when the network corrects it. Only for
/// comparing with itself: what is shown or saved uses [DateTime.now].
DateTime steadyNow() => _began.add(_since.elapsed);
