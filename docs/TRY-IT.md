VanishCam
=========

VanishCam is a camera for your calls that can make you vanish. It shows your
webcam's picture. Touch two fingers to your forehead and you dissolve into
specks and are gone; the room stays. Do it again and you come back.

You need Windows 11 and a webcam, with camera access switched on: Settings,
Privacy & security, Camera. Both "Camera access" and "Let desktop apps access
your camera" must be on. `vanishcam doctor` tells you if they are not.


Before you start
----------------

1. If you downloaded a zip, right-click it, choose Properties, tick
   "Unblock" and press OK. Then unzip it.
2. Keep all the files and folders together in one folder.
3. Open a terminal in that folder.

Windows may warn that the publisher is unknown the first time you run
vanishcam.exe. The build is not signed yet. Choose "More info", then
"Run anyway".


1. Start it
-----------

  .\vanishcam start

The first start adds the camera to Windows, and Windows asks for
administrator permission. That happens once, and again only after you update
VanishCam. If something is not right, this says what:

  .\vanishcam doctor


2. Choose the camera in your app
--------------------------------

Open the app you use and choose the camera called "VanishCam (Windows Virtual
Camera)". The words in brackets are added by Windows to every virtual camera.

  - Windows Camera app (switch camera with the button at the top right)
  - a browser: Google Meet, or any webcam test page
  - Zoom: Settings, Video
  - Teams: Settings, Devices

You should see yourself, as with your webcam. VanishCam only switches the
webcam on while an app is using the camera.

A webcam can be used by one app at a time. If your app was already using the
webcam itself, switch it to VanishCam, so VanishCam can have the webcam. If
the camera shows a dark card with words on it, the words say what is wrong.

Got more than one webcam?

  .\vanishcam webcams           lists them
  .\vanishcam webcam 2          uses the second one


3. Vanish
---------

With an app showing the VanishCam camera: raise your index and middle
fingers, curl the other two, touch the fingertips to your forehead and hold
for a moment. You dissolve. The same gesture brings you back.

It can also be done from the terminal, gestures or not:

  .\vanishcam disappear
  .\vanishcam reappear
  .\vanishcam toggle            whichever applies

Nothing has to be photographed first. The camera keeps running, and the
room around you stays live. Only the place your body covers is filled in,
because a webcam cannot see through you.

VanishCam learns your room by itself for that, from wherever you are not,
while the picture runs. It takes a second or two to begin with.

The part of the room right behind where you have been sitting all along is
the one part it has never seen, so there it guesses: a soft blur of the
colours around it. On a plain wall you cannot tell. On a bookshelf you can.
To give it the real thing, lean well aside or step out of the picture for
two seconds, once. `vanishcam status` says how much of the room it knows.


4. The room
-----------

  .\vanishcam background status     how much of the room is known

What it learns is kept in memory only. After a restart it learns the room
again. If the webcam is moved, it notices within a second or so and starts
over.

If you would rather give it the whole room at once, take a photo of it
empty. The photo is kept for next time:

  .\vanishcam background capture

You get five seconds to step out of the picture. If you are still in it,
VanishCam waits for you to leave.

  .\vanishcam background capture --delay 10     more time to get out
  .\vanishcam background capture --anyway       take it even if VanishCam
                                                thinks someone is in it: it
                                                can mistake a coat on a chair
  .\vanishcam background clear                  forget the room and throw
                                                the photo away
  .\vanishcam set learn_room off                use only a photo you took


5. Gestures
-----------

There are five to choose from. One is in use at a time, and it both hides you
and brings you back.

The `gestures` folder has a picture of each. Double-click one to open it in
your browser.

  .\vanishcam gestures              lists them and says how each is done
  .\vanishcam gesture use wipe      forehead, wipe, poof, circle or snap
  .\vanishcam gesture off           stop looking for gestures
  .\vanishcam gesture on

To learn a gesture, or to see why one is not counting:

  .\vanishcam overlay on

The camera's picture then shows what VanishCam sees: your hand's bones, the
place on your face the gesture uses, and along the bottom, in words, what it
is waiting for. Look at it in the Windows Camera app. Everyone who sees your
camera sees the overlay too, so switch it off before a real call:

  .\vanishcam overlay off

While the overlay is on, each frame waits until your hand has been found in
it, so the drawing sits on your hand and does not trail behind it. That holds
the picture back by a few thousandths of a second. `vanishcam status` says
whether your PC keeps up: "Overlay on, drawn on the same frame it was
measured from". On a PC too slow for that, the drawing follows a little
behind, and the line says by how much.

A gesture counts once. Take your hand away before making it again. If poses
fire too easily or not easily enough, change how long they must be held:

  .\vanishcam set hold 0.6          seconds; 0.4 to begin with

If a gesture misbehaves, this helps to find out why:

  .\vanishcam record my-gesture.jsonl

It writes ten seconds of the tracked points of your hands and face to a file,
as numbers. No picture is kept, so the file shows nobody. Make the gesture a
few times while it records, and send the file along with what happened.

Things you can change, and the values they have now:

  .\vanishcam get
  .\vanishcam set duration 2        a slower dissolve
  .\vanishcam set direction left    specks drift left; also up, down, right
  .\vanishcam set particles 60000   more, finer specks


6. Extras, all off until you switch them on
-------------------------------------------

The dashboard is a page in your browser with the live preview, what VanishCam
is doing, and the five gestures to pick from. It is the easy place to try a
gesture out. It can change nothing but the gesture.

  .\vanishcam dashboard on      switches it on and prints its link
  .\vanishcam dashboard open    opens it in your browser
  .\vanishcam dashboard off

Only this PC can open the page, and only with the link the command gives.
While its preview is showing, the webcam is on. It uses port 48226; if
something else has that port, `vanishcam set dashboard_port 48300` moves it.

The icon by the clock has a small menu: disappear or reappear, take the photo
of the empty room, open the dashboard, stop.

  .\vanishcam tray on
  .\vanishcam tray off

A keyboard shortcut that works from any app, for when your hands are on the
keys anyway:

  .\vanishcam set shortcut ctrl+alt+v
  .\vanishcam set shortcut off

Starting when you sign in to Windows:

  .\vanishcam autostart on
  .\vanishcam autostart off

A window may flash for a moment at sign-in. If you move this folder, run
`autostart on` again from the new place.


Other commands
--------------

  .\vanishcam status            what it is doing, and how fast. With an app
                                showing the camera, "Delay" is how many
                                milliseconds VanishCam adds to the picture
  .\vanishcam selftest          checks the camera with a test card. Run it
                                while no app is using the camera
  .\vanishcam logs              the end of the logs
  .\vanishcam stop              the camera goes from camera lists


What to report
--------------

For each app: do you see yourself through the VanishCam camera, does the
gesture work, and does vanishing look right? In Zoom or Teams, if you can,
also check what the other side of a call sees, not just your own preview.

If something does not work, send the output of these:

  .\vanishcam status
  .\vanishcam doctor
  .\vanishcam logs


What it keeps
-------------

  %LOCALAPPDATA%\VanishCam\settings.toml      your settings
  %LOCALAPPDATA%\VanishCam\background.bin     the photo of your empty room,
                                              if you took one
  %LOCALAPPDATA%\VanishCam\logs               its log

VanishCam makes no network connections. Nothing leaves your PC.


Removing it
-----------

  .\vanishcam stop
  .\vanishcam camera uninstall

That removes the camera from Windows. Then delete this folder, and
%LOCALAPPDATA%\VanishCam if you want the settings and the photo gone too.

THIRD-PARTY.txt says what VanishCam is built from.
