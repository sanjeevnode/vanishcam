VanishCam
=========

VanishCam is a camera for your calls that can make you vanish. It shows your
webcam's picture. When you tell it to, you dissolve into specks and are gone;
the room stays. Tell it again and you come back.

In this build you tell it from the terminal. The hand gesture comes in the
next build.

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


3. Take the photo of your empty room
------------------------------------

When you vanish, a photo of the room without you takes your place. Take it
once, with the webcam where it will stay:

  .\vanishcam background capture

You get five seconds to step out of the picture. If you are still in it,
VanishCam waits for you to leave. Take the photo again whenever the webcam
moves or the light changes a lot; `vanishcam status` says "needs recapture"
when the room no longer looks like the photo.

  .\vanishcam background capture --delay 10     more time to get out
  .\vanishcam background clear                  throw the photo away


4. Vanish
---------

  .\vanishcam disappear
  .\vanishcam reappear
  .\vanishcam toggle            whichever applies

It looks best when you sit still in front of the place you were in the photo,
and nothing behind you has moved since.

Things you can change, and the values they have now:

  .\vanishcam get
  .\vanishcam set duration 2        a slower dissolve
  .\vanishcam set direction left    specks drift left; also up, down, right
  .\vanishcam set particles 60000   more, finer specks


Other commands
--------------

  .\vanishcam status            what it is doing, and how fast
  .\vanishcam selftest          checks the camera with a test card. Run it
                                while no app is using the camera
  .\vanishcam logs              the end of the logs
  .\vanishcam stop              the camera goes from camera lists


What to report
--------------

For each app: do you see yourself through the VanishCam camera, and does
vanishing look right? In Zoom or Teams, if you can, also check what the other
side of a call sees, not just your own preview.

If something does not work, send the output of these:

  .\vanishcam status
  .\vanishcam doctor
  .\vanishcam logs


What it keeps
-------------

  %LOCALAPPDATA%\VanishCam\settings.toml      your settings
  %LOCALAPPDATA%\VanishCam\background.bin     the photo of your empty room
  %LOCALAPPDATA%\VanishCam\logs               its log

VanishCam makes no network connections. Nothing leaves your PC.


Removing it
-----------

  .\vanishcam stop
  .\vanishcam camera uninstall

That removes the camera from Windows. Then delete this folder, and
%LOCALAPPDATA%\VanishCam if you want the settings and the photo gone too.

THIRD-PARTY.txt says what VanishCam is built from.
