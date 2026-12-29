// hmux-sim: shows one iOS simulator and takes input for it. The background
// server runs it; see docs/superpowers/specs/2026-12-28-simulator-pane-design.md.
#import "sim.h"
#import "still.h"
#import "video.h"
#import "wire.h"
static void run(Sim *sim, Video *video, Still *still, NSDictionary *o) {
  NSString *t = o[@"t"], *s = o[@"s"];
  // `given`: the device was given input.
  BOOL given = YES;
  if ([t isEqual:@"touch"]) [sim touch:o[@"phase"] x:[o[@"x"] doubleValue] y:[o[@"y"] doubleValue]];
  else if ([t isEqual:@"key"]) [sim key:[o[@"usage"] unsignedIntValue] down:[o[@"down"] boolValue]];
  else if ([t isEqual:@"text"] && [s isKindOfClass:NSString.class]) [sim text:s];
  else if ([t isEqual:@"home"]) [sim home];
  else if ([t isEqual:@"rotate"]) { if ([sim rotate]) video.about = still.about = sim.about; }
  else if ([t isEqual:@"letgo"]) given = [sim letGo];
  else {
    given = NO;
    if ([t isEqual:@"size"]) video.maxHeight = MAX(100, [o[@"maxHeight"] intValue]);
    else if ([t isEqual:@"video"]) { video.on = [o[@"on"] boolValue]; if (![o[@"on"] boolValue]) given = [sim letGo]; }
    else if ([t isEqual:@"keyframe"]) [video fullPicture];
    else if ([t isEqual:@"look"]) [still look:[o[@"n"] intValue]];
  }
  if (given) [still input];
}
int main(int argc, char **argv) { @autoreleasepool {
  NSString *cmd = argc > 1 ? @(argv[1]) : @"";
  if ([cmd isEqual:@"check"]) {
    NSDictionary *c = sim_check();
    puts([[NSString alloc] initWithData:[NSJSONSerialization dataWithJSONObject:c options:0 error:nil] encoding:NSUTF8StringEncoding].UTF8String);
    return ![c[@"ok"] boolValue];
  }
  BOOL turned = argc == 7 && !strcmp(argv[5], "--orientation");
  if (![cmd isEqual:@"stream"] || (argc != 5 && !turned) || strcmp(argv[3], "--max-height") || atoi(argv[4]) < 100) {
    fputs("usage: hmux-sim check | stream <udid> --max-height <px> [--orientation <0|90|180|270>]\n", stderr);
    return 2;
  }
  signal(SIGPIPE, SIG_IGN);
  NSDictionary *error = nil;
  Sim *sim = [Sim open:@(argv[2]) error:&error];
  if (!sim) { wire_json(1, WireError, error); return 1; }
  if (turned) {
    // Told again: it may have been started anew since.
    sim.orientation = atoi(argv[6]);
    [sim turnTo:sim.orientation];
  }
  Video *video = [[Video alloc] initWithMaxHeight:atoi(argv[4])];
  video.about = sim.about;
  Still *still = [Still new];
  still.about = sim.about;
  [sim watch:^(IOSurface *s) { [video show:s]; [still changed:s]; }];
  [sim whenHere:^{ [video alive]; } gone:^{ wire_json(1, WireError, @{@"code" : @"shutdown", @"message" : @"the simulator was shut down"}); _exit(0); }];
  char *line = NULL;
  size_t cap = 0;
  ssize_t n;
  while ((n = getline(&line, &cap, stdin)) > 0) @autoreleasepool {
    id o = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:line length:(size_t)n] options:0 error:nil];
    if ([o isKindOfClass:NSDictionary.class]) run(sim, video, still, o);
  }
  [sim letGo];
  usleep(100000);  // for the message to go out
  _exit(0);
} }
